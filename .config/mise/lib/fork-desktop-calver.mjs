import * as NodeFS from "node:fs";
import * as NodeURL from "node:url";

const manifestPath = ".github/release-please-manifest.json";

export function parseCalver(version) {
  const match =
    typeof version === "string" && /^([1-9]\d{3})\.([1-9]\d{2,3})\.(0|[1-9]\d*)$/.exec(version);
  if (!match) throw new Error(`Expected a YYYY.MDD.N desktop version, received ${version}`);

  const year = Number(match[1]);
  const monthDay = Number(match[2]);
  const month = Math.floor(monthDay / 100);
  const day = monthDay % 100;
  const sequence = Number(match[3]);
  const date = new Date(Date.UTC(year, month - 1, day));
  if (
    date.getUTCFullYear() !== year ||
    date.getUTCMonth() + 1 !== month ||
    date.getUTCDate() !== day ||
    !Number.isSafeInteger(sequence)
  ) {
    throw new Error(`Invalid desktop CalVer date or sequence: ${version}`);
  }
  return { year, monthDay, sequence };
}

export function validateNextVersion(previous, requested) {
  const next = parseCalver(requested);
  const last = previous === "0.0.0" ? undefined : parseCalver(previous);
  const nextDay = next.year * 10000 + next.monthDay;
  const lastDay = last ? last.year * 10000 + last.monthDay : 0;
  const nextSequence = last && nextDay === lastDay ? last.sequence + 1 : 0;
  if (nextDay < lastDay || next.sequence !== nextSequence) {
    throw new Error(`Desktop version ${requested} does not follow ${previous}`);
  }
}

function packageTrack(version) {
  const nightly = /^([\d.]+)-nightly\.(\d{4})(\d{2})(\d{2})\.(0|[1-9]\d*)$/.exec(version);
  if (!nightly) {
    parseCalver(version);
    return "stable";
  }
  const [, base, year, month, day, build] = nightly;
  parseCalver(base);
  parseCalver(`${year}.${Number(month)}${day}.${build}`);
  return "nightly";
}

function printRequestedVersion() {
  const config = JSON.parse(NodeFS.readFileSync(".github/release-please-config.json", "utf8"));
  const requested = config.packages["."]["release-as"];
  if (requested !== undefined) {
    const current = JSON.parse(NodeFS.readFileSync(manifestPath, "utf8"))["."];
    if (current === requested) parseCalver(requested);
    else validateNextVersion(current, requested);
    console.log(requested);
  }
}

if (process.argv[1] && NodeURL.pathToFileURL(process.argv[1]).href === import.meta.url) {
  const args = process.argv.slice(2);
  if (args.length === 0) {
    printRequestedVersion();
  } else if (args.length === 2 && args[0] === "validate") {
    parseCalver(args[1]);
  } else if (args.length === 2 && args[0] === "track") {
    console.log(packageTrack(args[1]));
  } else {
    throw new Error(
      "Usage: fork-desktop-calver.mjs [validate YYYY.MDD.N | track YYYY.MDD.N[-nightly.YYYYMMDD.N]]",
    );
  }
}
