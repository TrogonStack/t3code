import * as HostProcess from "@t3tools/shared/HostProcess";
import * as HttpObservability from "@t3tools/shared/httpObservability";
import { makeLocalFileTracer, makeTraceSink } from "@t3tools/shared/observability";
import * as SharedObservability from "@t3tools/shared/observability";
import * as OtelEnvironment from "@t3tools/shared/otelEnvironment";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Metric from "effect/Metric";
import * as References from "effect/References";
import * as Tracer from "effect/Tracer";
import * as OtlpExporter from "effect/observability/OtlpExporter";
import * as OtlpMetrics from "effect/observability/OtlpMetrics";
import * as OtlpTracer from "effect/observability/OtlpTracer";
import * as Statement from "effect/sql/Statement";

import * as ServerConfig from "../config.ts";
import * as ResourceAttribution from "../resourceTelemetry/ResourceAttribution.ts";
import * as ServerLogger from "../serverLogger.ts";
import * as BrowserTraceCollector from "./BrowserTraceCollector.ts";
import * as HeapAttribution from "./HeapAttribution.ts";
import * as Metrics from "./Metrics.ts";
import * as OtlpExportFailures from "./OtlpExportFailures.ts";

// Pull-based registration: the exporter reads the sink's counters at snapshot time, so
// tracing never pays an Effect metric update.
const registerTraceMetrics = Effect.fnUntraced(function* (
  stats: SharedObservability.TraceSinkStats,
) {
  const context = yield* Effect.context<never>();
  const counter = (metric: Metric.Counter<number>, read: () => number) =>
    Metric.registerUnsafe(metric, context, {
      get: () => ({ count: read(), incremental: true }),
      update: () => {},
      modify: () => {},
    });
  const registrations = [
    counter(Metrics.traceSpansWrittenTotal, () => stats.spansWritten),
    counter(Metrics.traceSpansSampledOutTotal, () => stats.spansSampledOut),
    counter(Metrics.traceSpansDroppedTotal, () => stats.spansDropped),
    counter(Metrics.traceBytesWrittenTotal, () => stats.bytesWritten),
    Metric.registerUnsafe(Metrics.traceBufferHighWaterBytes, context, {
      get: () => ({ value: stats.bufferHighWaterBytes }),
      update: () => {},
      modify: () => {},
    }),
  ];
  yield* Effect.addFinalizer(() =>
    Effect.sync(() => {
      for (const registration of registrations) registration.remove();
    }),
  );
});

export const layer = Layer.unwrap(
  Effect.gen(function* () {
    const config = yield* ServerConfig.ServerConfig;

    const traces = config.otlpTracesExport;
    const metrics = config.otlpMetricsExport;
    // Keep serialization in context for the browser trace forwarder's exporter.
    const layerSerialization = SharedObservability.layerOtlpSerialization(traces.protocol);
    const resource = ServerConfig.otlpResource(config, yield* HostProcess.Hostname);
    const attribution = yield* ResourceAttribution.ResourceAttribution;

    const layerTraceReferences = Layer.mergeAll(
      Layer.succeed(Tracer.MinimumTraceLevel, config.traceMinLevel),
      Layer.succeed(References.TracerTimingEnabled, config.traceTimingEnabled),
      // Preserve SQL spans while awaiting connections so lock waits can be recorded on them.
      Layer.succeed(Statement.SpanPropagationEnabled, true),
      HttpObservability.layer,
    );

    const layerTracer = Layer.unwrap(
      Effect.gen(function* () {
        const sink = yield* makeTraceSink({
          filePath: config.serverTracePath,
          maxBytes: config.traceMaxBytes,
          maxFiles: config.traceMaxFiles,
          batchWindowMs: config.traceBatchWindowMs,
          onFlush: (stats) =>
            attribution.record({
              component: "server-trace",
              operation: "append",
              logicalWriteBytes: stats.logicalWriteBytes,
              count: stats.count,
              durationMs: stats.durationMs,
            }),
        });
        yield* registerTraceMetrics(sink.stats);
        const delegate =
          config.otlpTracesUrl === undefined
            ? undefined
            : yield* OtlpTracer.make({
                url: config.otlpTracesUrl,
                exportInterval: `${traces.exportIntervalMs} millis`,
                headers: traces.headers,
                resource,
              }).pipe(Effect.provide(OtlpExportFailures.layer("traces")));

        const sampleRoutineSpans = ServerConfig.sampleRoutineSpans(config);
        const tracer = yield* makeLocalFileTracer({
          filePath: config.serverTracePath,
          maxBytes: config.traceMaxBytes,
          maxFiles: config.traceMaxFiles,
          batchWindowMs: config.traceBatchWindowMs,
          sink,
          sampleRoutineSpans,
          ...(delegate ? { delegate } : {}),
        });

        const heapAttribution = yield* HeapAttribution.make(tracer);
        yield* heapAttribution.run;

        return Layer.mergeAll(
          Layer.succeed(Tracer.Tracer, heapAttribution.tracer),
          BrowserTraceCollector.layer(sink, { sampleRoutineSpans }),
        );
      }),
    ).pipe(Layer.provide(OtlpExporter.layerFlusher), Layer.provideMerge(layerSerialization));

    const metricsLayer =
      config.otlpMetricsUrl === undefined
        ? Layer.empty
        : OtlpMetrics.layer({
            url: config.otlpMetricsUrl,
            exportInterval: `${metrics.exportIntervalMs} millis`,
            headers: metrics.headers,
            resource,
          }).pipe(
            Layer.provide(OtlpExportFailures.layer("metrics")),
            Layer.provide(SharedObservability.layerOtlpSerialization(metrics.protocol)),
          );

    const layerOtelWarnings = Layer.effectDiscard(
      Effect.forEach(config.otelEnvironment.warnings, (warning) => Effect.logWarning(warning)),
    );

    return layerOtelWarnings.pipe(
      Layer.provideMerge(
        Layer.mergeAll(ServerLogger.layer, layerTraceReferences, layerTracer, metricsLayer),
      ),
      Layer.provide(
        OtelEnvironment.layerResourceAttributes(config.otelEnvironment.resourceAttributes),
      ),
    );
  }),
);
