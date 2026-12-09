import type * as Path from "effect/Path";

const GUEST_WORKSPACE_ROOT = "/workspace";

function relativeWithin(path: Path.Path, root: string, target: string) {
  if (!path.isAbsolute(target) || target.includes("\0")) return null;
  const relative = path.relative(root, target);
  return relative === ".." || relative.startsWith(`..${path.sep}`) || path.isAbsolute(relative)
    ? null
    : relative.split(path.sep).join("/");
}

export function guestAbsolutePath(path: Path.Path, workspaceRoot: string, target: string) {
  return (
    relativeWithin(path, workspaceRoot, target) ??
    relativeWithin(path, GUEST_WORKSPACE_ROOT, target)
  );
}

export function guestWorkspacePath(
  path: Path.Path,
  workspaceRoot: string,
  cwd: string,
  requested: string,
  allowAbsolute = false,
) {
  if (relativeWithin(path, workspaceRoot, cwd) === null || requested.includes("\0")) return null;
  if (path.isAbsolute(requested)) {
    if (!allowAbsolute) return null;
    const operationPath = guestAbsolutePath(path, workspaceRoot, requested);
    return operationPath === null ? null : { operationPath, relativePath: requested };
  }
  const target = path.resolve(cwd, requested);
  const relativePath = relativeWithin(path, cwd, target);
  const operationPath = relativeWithin(path, workspaceRoot, target);
  return relativePath === null || operationPath === null ? null : { operationPath, relativePath };
}

export function isGuestGitMetadata(path: string) {
  return path.split("/").some((segment) => segment.toLowerCase() === ".git");
}
