/**
 * The `create_spec` of an offering: the provider-specific part of a sandbox spec.
 * The platform owns its contents, so it is carried as opaque JSON.
 */
export type SandboxSpec = Readonly<Record<string, unknown>>;

const isObject = (value: unknown): value is SandboxSpec =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** Parses an image the way `sandbox create --image` does. */
function ociReference(image: string, defaultRegistry: string) {
  let remainder = image;
  let registry = defaultRegistry;
  const slash = remainder.indexOf("/");
  const host = slash > 0 ? remainder.slice(0, slash) : "";
  if (host.includes(".") || host.includes(":") || host === "localhost") {
    registry = host;
    remainder = remainder.slice(slash + 1);
  }
  const at = remainder.indexOf("@");
  const name = at >= 0 ? remainder.slice(0, at) : remainder;
  const colon = name.lastIndexOf(":");
  const tag = colon > 0 ? name.slice(colon + 1) : at >= 0 ? undefined : "latest";
  return {
    registry,
    repository: colon > 0 ? name.slice(0, colon) : name,
    ...(tag === undefined ? {} : { tag }),
    ...(at >= 0 ? { digest: remainder.slice(at + 1) } : {}),
  };
}

/** The offered spec, with only its image reference replaced by an operator's image. */
export function resolveSandboxSpec(
  offered: SandboxSpec | undefined,
  override: string | undefined,
): SandboxSpec | undefined {
  if (override === undefined) return offered;
  const image = isObject(offered?.image) ? offered.image : { kind: "registry" };
  const offeredReference = isObject(image.reference) ? image.reference : {};
  const { registry, tag, digest } = offeredReference;
  // A provider template is a bare name, passed on unchanged.
  const reference =
    registry === "" && tag == null && digest == null
      ? { registry: "", repository: override }
      : ociReference(override, typeof registry === "string" ? registry : "docker.io");
  return {
    ...(offered ?? { cpu_seconds: 3600, memory_mib: 512, boot_mode: "bare" }),
    image: { ...image, reference },
  };
}
