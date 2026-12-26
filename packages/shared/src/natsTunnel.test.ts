import { describe, expect, it } from "@effect/vitest";
import * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Fiber from "effect/Fiber";
import * as TestClock from "effect/testing/TestClock";

import { natsBrokerProblem } from "./natsBroker.ts";
import { type NatsTunnel, withNatsTunnel } from "./natsTunnel.ts";
import { TestBroker, TestFrame, testFrame } from "./natsTunnel.testkit.ts";

const KB = 1024;
const MB = 1024 * KB;

/** Lets every fiber and every message in flight run, without time passing. */
const settle = Effect.repeat(Effect.yieldNow, { times: 40 });

/** In steps, so the two sides can answer each other's pings. */
const pass = Effect.fnUntraced(function* (minutes: number) {
  for (let step = 0; step < minutes * 4; step += 1) {
    yield* TestClock.adjust("15 seconds");
    yield* settle;
  }
});

const open = Effect.fnUntraced(function* (
  broker: TestBroker,
  from: string,
  to: string,
  options: {
    readonly streamed?: boolean;
    /** Offers itself like a host, instead of starting. */
    readonly waits?: boolean;
    readonly onData?: Effect.Effect<void>;
  } = {},
) {
  const received: Array<string | Uint8Array> = [];
  const heads: Array<unknown> = [];
  const closes: Array<unknown> = [];
  let ended = 0;
  const opened = yield* Deferred.make<NatsTunnel>();
  const finished = yield* Deferred.make<void>();
  const fiber = yield* withNatsTunnel(
    {
      connection: broker.connect(),
      receiveSubject: from,
      ...(options.waits ? { answerSubject: to } : {}),
      ...(options.streamed ? { streamed: true } : {}),
    },
    Effect.fnUntraced(function* (tunnel) {
      if (!options.waits) yield* tunnel.start(to);
      yield* Deferred.succeed(opened, tunnel);
      const read = Effect.gen(function* () {
        const event = yield* tunnel.next;
        if (event.type === "head") heads.push(event.head);
        else if (event.type === "end") ended += 1;
        else {
          received.push(event.data);
          yield* options.onData ?? Effect.void;
        }
      });
      yield* Effect.raceFirst(Effect.forever(read), Deferred.await(finished));
    }),
  ).pipe(
    Effect.onExit((exit) =>
      Effect.sync(() => void closes.push(Exit.isFailure(exit) ? Cause.squash(exit.cause) : "done")),
    ),
    Effect.forkScoped,
  );
  return {
    tunnel: yield* Deferred.await(opened),
    received,
    heads,
    closes,
    ended: () => ended,
    finish: Deferred.succeed(finished, undefined),
    interrupt: Fiber.interrupt(fiber),
  };
});

const pair = Effect.fnUntraced(function* (
  broker: TestBroker,
  options: Parameters<typeof open>[3] = {},
) {
  const right = yield* open(broker, "up", "down", { ...options, waits: true });
  const left = yield* open(broker, "down", "up");
  return { left, right };
});

/** A tunnel whose other side is the test, writing raw frames. */
const victim = Effect.fnUntraced(function* (options: Parameters<typeof open>[3] = {}) {
  const broker = new TestBroker();
  const side = yield* open(broker, "up", "down", { ...options, waits: true });
  const attacker = broker.connect();
  let sequence = 0;
  return {
    ...side,
    broker,
    send: (type: number, payload?: Uint8Array | string) =>
      attacker.publish("up", testFrame(type, sequence++, payload)),
  };
});

describe("carrying data", () => {
  it.effect("keeps order, kind and content across a small broker limit", () =>
    Effect.gen(function* () {
      const broker = new TestBroker(4 * KB);
      const { left, right } = yield* pair(broker);
      const bytes = Uint8Array.from({ length: 50_000 }, (_, index) => index % 251);
      const text = "añ😀".repeat(5_000);
      yield* left.tunnel.sendHead({ status: 200, headers: [["a", "b"]] });
      yield* left.tunnel.send("");
      yield* left.tunnel.send(bytes);
      yield* left.tunnel.send(text);
      yield* left.tunnel.end;
      yield* settle;
      expect(right.heads).toEqual([{ status: 200, headers: [["a", "b"]] }]);
      expect(right.received).toEqual(["", bytes, text]);
      expect(right.ended()).toBe(1);
      expect(Math.max(...broker.published.map(({ data }) => data.byteLength))).toBe(4 * KB);
    }),
  );

  it.effect("hands over parts as they arrive when the body has no message bounds", () =>
    Effect.gen(function* () {
      const { left, right } = yield* pair(new TestBroker(), { streamed: true });
      yield* left.tunnel.send(new Uint8Array(1 * MB));
      yield* settle;
      expect(right.received.length).toBeGreaterThan(1);
      expect(right.received.every((part) => part.length <= 256 * KB)).toBe(true);
    }),
  );

  it.effect("ends on a lost message instead of delivering what follows it", () =>
    Effect.gen(function* () {
      const broker = new TestBroker();
      broker.drop = (subject, index) => subject === "up" && index === 2;
      const { left, right } = yield* pair(broker);
      for (const text of ["one", "two", "three"]) {
        yield* left.tunnel.send(text);
        yield* settle;
      }
      expect(right.received).toEqual(["one"]);
      expect(right.closes).toMatchObject([{ code: 1006, clean: false }]);
      expect(left.closes).toHaveLength(1);
    }),
  );

  it.effect("stops sending while the reader is behind, and goes on once it catches up", () =>
    Effect.gen(function* () {
      const broker = new TestBroker();
      const readers: Array<() => void> = [];
      const { left, right } = yield* pair(broker, {
        onData: Effect.callback((resume) => {
          readers.push(() => resume(Effect.void));
        }),
      });
      let sent = 0;
      yield* left.tunnel
        .send(new Uint8Array(100 * KB))
        .pipe(
          Effect.andThen(Effect.sync(() => (sent += 1))),
          Effect.repeat({ times: 63 }),
          Effect.forkScoped,
        );
      yield* settle;
      expect(sent).toBeGreaterThan(0);
      expect(sent).toBeLessThanOrEqual(10);
      for (let turn = 0; turn < 200 && right.received.length < 64; turn += 1) {
        readers.shift()?.();
        yield* settle;
      }
      expect(sent).toBe(64);
      expect(right.received).toHaveLength(64);
      expect(left.closes).toEqual([]);
    }),
  );

  it.effect("tells the other side how it closed, and lets go of its subscription", () =>
    Effect.gen(function* () {
      const broker = new TestBroker();
      const { left, right } = yield* pair(broker);
      yield* left.tunnel.close(4001, "done");
      yield* left.finish;
      yield* settle;
      expect(left.closes).toEqual(["done"]);
      expect(right.closes).toMatchObject([{ code: 4001, reason: "done", clean: true }]);
      expect(broker.subscriptions.size).toBe(0);
    }),
  );

  it.effect("closes when the other side goes silent, but not while it answers", () =>
    Effect.gen(function* () {
      const { left } = yield* pair(new TestBroker());
      yield* pass(10);
      expect(left.closes).toEqual([]);
      const alone = yield* victim();
      alone.send(TestFrame.Ping);
      yield* pass(3);
      expect(alone.closes).toMatchObject([{ clean: false }]);
    }),
  );
});

describe("a peer that breaks the rules", () => {
  it.effect("cannot queue more than the window behind a slow reader", () =>
    Effect.gen(function* () {
      const { send, closes, broker } = yield* victim({ onData: Effect.never });
      for (let index = 0; index < 8; index += 1) send(TestFrame.Binary, new Uint8Array(256 * KB));
      yield* settle;
      expect(closes).toMatchObject([{ code: 1006, clean: false }]);
      expect(broker.subscriptions.size).toBe(0);
    }),
  );

  it.effect("cannot queue endless empty messages", () =>
    Effect.gen(function* () {
      const { send, closes } = yield* victim({ onData: Effect.never });
      for (let index = 0; index < 50_000; index += 1) send(TestFrame.Binary);
      yield* settle;
      expect(closes).toHaveLength(1);
    }),
  );

  it.effect("cannot build an unlimited message out of parts", () =>
    Effect.gen(function* () {
      const { send, closes } = yield* victim();
      for (let index = 0; index < 300 && closes.length === 0; index += 1) {
        send(TestFrame.BinaryPart, new Uint8Array(256 * KB));
        yield* settle;
      }
      expect(closes).toMatchObject([{ reason: "A NATS message was too large." }]);
    }),
  );

  it.effect("cannot build one out of endless empty parts either", () =>
    Effect.gen(function* () {
      const { send, closes } = yield* victim();
      for (let turn = 0; turn < 200 && closes.length === 0; turn += 1) {
        for (let index = 0; index < 3_000; index += 1) send(TestFrame.BinaryPart);
        yield* settle;
      }
      expect(closes).toMatchObject([{ reason: "A NATS message was too large." }]);
    }),
  );

  it.effect("cannot claim to have read more than it was sent", () =>
    Effect.gen(function* () {
      const { send, closes } = yield* victim();
      send(TestFrame.Credit, Uint8Array.of(0xff, 0xff, 0xff, 0xff));
      yield* settle;
      expect(closes).toHaveLength(1);
    }),
  );

  it.effect.each([
    ["an unknown type", 99, ""],
    ["broken headers", TestFrame.Head, "{"],
    ["a broken close", TestFrame.Close, "nope"],
    ["a short credit", TestFrame.Credit, "x"],
  ] as const)("ends on %s", ([_name, type, payload]) =>
    Effect.gen(function* () {
      const { send, closes } = yield* victim();
      send(type, payload);
      yield* settle;
      expect(closes).toMatchObject([{ clean: false }]);
    }),
  );

  it.effect("ends on a frame too short to read, and on a second set of headers", () =>
    Effect.gen(function* () {
      const short = yield* victim();
      short.broker.connect().publish("up", Uint8Array.of(1));
      const twice = yield* victim();
      twice.send(TestFrame.Head, '{"status":200,"headers":[]}');
      twice.send(TestFrame.Head, '{"status":200,"headers":[]}');
      yield* settle;
      expect(short.closes).toHaveLength(1);
      expect(twice.closes).toHaveLength(1);
    }),
  );
});

describe("starting", () => {
  it.effect("says nothing until it is picked, and gives up its place if it never is", () =>
    Effect.gen(function* () {
      const broker = new TestBroker();
      const host = yield* open(broker, "up", "down", { waits: true });
      yield* host.tunnel.send("too early");
      yield* host.tunnel.sendHead({ status: 200, headers: [] });
      yield* pass(0.5);
      expect(host.closes).toHaveLength(1);
      expect(broker.published).toEqual([]);
      expect(broker.subscriptions.size).toBe(0);
    }),
  );

  it.effect("tells the device at once when its first frame was lost", () =>
    Effect.gen(function* () {
      const broker = new TestBroker();
      broker.drop = (_subject, index) => index === 0;
      const { left, right } = yield* pair(broker);
      yield* left.tunnel.send("hello");
      yield* settle;
      expect(right.received).toEqual([]);
      expect(left.closes).toMatchObject([{ reason: "NATS dropped part of the stream." }]);
    }),
  );
});

describe("ending what no longer moves", () => {
  it.effect("ends an exchange that only pings, but never a quiet socket", () =>
    Effect.gen(function* () {
      const exchange = yield* victim({ streamed: true });
      const socket = yield* victim();
      for (let turn = 0; turn < 28; turn += 1) {
        exchange.send(TestFrame.Ping);
        socket.send(TestFrame.Ping);
        yield* pass(0.25);
      }
      expect(exchange.closes).toMatchObject([
        { reason: "Nothing moved over NATS for five minutes." },
      ]);
      expect(socket.closes).toEqual([]);
    }),
  );

  it.effect("lets a slow reader finish what arrived before the other side closed", () =>
    Effect.gen(function* () {
      const broker = new TestBroker();
      let release = () => {};
      const host = yield* open(broker, "up", "down", { streamed: true, waits: true });
      const device = yield* open(broker, "down", "up", {
        streamed: true,
        onData: Effect.callback((resume) => {
          release = () => resume(Effect.void);
        }),
      });
      yield* settle;
      for (const text of ["one", "two"]) {
        yield* host.tunnel.send(new TextEncoder().encode(text));
      }
      yield* host.tunnel.end;
      yield* host.finish;
      yield* pass(20);
      expect(device.received).toHaveLength(1);
      expect(device.closes).toEqual([]);
      release();
      yield* settle;
      release();
      yield* settle;
      expect(device.received).toHaveLength(2);
      expect(device.ended()).toBe(1);
      expect(device.closes).toMatchObject([{ code: 1000, clean: true }]);
    }),
  );

  it.effect("does not let a closed device hold a place on the host", () =>
    Effect.gen(function* () {
      const { send, closes } = yield* victim({ streamed: true, onData: Effect.never });
      send(TestFrame.Binary, "stuck");
      send(TestFrame.Close, "{}");
      yield* pass(6);
      expect(closes).toHaveLength(1);
    }),
  );

  it.effect("does not take a repeated end for something moving", () =>
    Effect.gen(function* () {
      const { send, closes } = yield* victim({ streamed: true });
      send(TestFrame.End);
      send(TestFrame.End);
      yield* settle;
      expect(closes).toMatchObject([{ reason: "The other side sent more after its end." }]);
    }),
  );
});

it("refuses a broker whose messages are too small", () => {
  expect(natsBrokerProblem(new TestBroker(4 * KB).connect())).toBeNull();
  expect(natsBrokerProblem(new TestBroker(KB).connect())).toContain("1024 bytes");
});
