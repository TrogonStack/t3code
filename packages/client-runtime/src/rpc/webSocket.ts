import { makeT3WebSocket } from "@t3tools/shared/transport";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Socket from "effect/socket/Socket";

/** The socket half of `layerRemoteHttpClient`: an app's own sockets, able to use every route. */
export const layerRemoteWebSocket = (
  platform: Layer.Layer<Socket.WebSocketConstructor>,
): Layer.Layer<Socket.WebSocketConstructor> =>
  Layer.effect(
    Socket.WebSocketConstructor,
    Effect.map(Effect.service(Socket.WebSocketConstructor), (open) => makeT3WebSocket(open)),
  ).pipe(Layer.provide(platform));
