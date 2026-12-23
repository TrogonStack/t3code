use regex::Regex;
use std::sync::LazyLock;

const GENERATED_FILES: [&str; 23] = [
    ".terraform.lock.hcl",
    "bun.lock",
    "bun.lockb",
    "cargo.lock",
    "composer.lock",
    "deno.lock",
    "flake.lock",
    "gemfile.lock",
    "go.sum",
    "gradle.lockfile",
    "mix.lock",
    "npm-shrinkwrap.json",
    "package-lock.json",
    "package.resolved",
    "packages.lock.json",
    "pdm.lock",
    "pipfile.lock",
    "pnpm-lock.yaml",
    "podfile.lock",
    "poetry.lock",
    "pubspec.lock",
    "uv.lock",
    "yarn.lock",
];
const GENERATED_FOLDERS: [&str; 3] = ["__generated__", "_generated", "generated"];
const TEST_FOLDERS: [&str; 19] = [
    "__fixtures__",
    "__mocks__",
    "__snapshots__",
    "fakes",
    "fixture",
    "fixtures",
    "mock",
    "mocks",
    "stubs",
    "testdata",
    "__tests__",
    "__test__",
    "cypress",
    "e2e",
    "evals",
    "spec",
    "specs",
    "test",
    "tests",
];

static GENERATED_NAME: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(\.generated\.|\.gen\.|\.g\.dart$|\.pb\.go$|_pb2(_grpc)?\.py$|_pb\.(js|ts|d\.ts)$|\.pb\.(cc|h)$|\.min\.(js|css)$|\.([cm]?js|jsx|d\.[cm]?ts|css)\.map$)",
    )
    .ok()
});
static TEST_NAME: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i:\.snap$|\.(mocks?|fixtures?|stubs?|fakes?)\.[^.]+$)",
        r"|^([Mm]ocks?|[Ff]ixtures?|[Ss]tubs?|[Ff]akes?)([-_.A-Z]|$)",
        r"|(?i:\.(test|spec|e2e|eval|stories)\.[^.]+$|\.(test|spec)-d\.[cm]?[jt]sx?$",
        r"|\.cy\.[cm]?[jt]sx?$|_(tests?|spec)\.[^.]+$|^test_.+\.py$|^tests\.py$",
        r"|^conftest\.py$|^(vitest|jest)\.setup\.[^.]+$)",
        r"|(Tests?|Spec)\.(java|kt|kts|scala|groovy|cs|php|swift|m)$",
    ))
    .ok()
});

fn matches(pattern: &LazyLock<Option<Regex>>, name: &str) -> bool {
    pattern
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(name))
}

/// Whether the "Hide test files" filter leaves this file out: tests and what they run on.
pub(super) fn is_test(path: &str) -> bool {
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let within = |names: &[&str]| {
        folders
            .split('/')
            .any(|folder| names.contains(&folder.to_lowercase().as_str()))
    };
    let generated = GENERATED_FILES.contains(&name.to_lowercase().as_str())
        || matches(&GENERATED_NAME, name)
        || within(&GENERATED_FOLDERS);
    !generated && (matches(&TEST_NAME, name) || within(&TEST_FOLDERS))
}

#[cfg(test)]
mod tests {
    use super::is_test;

    #[test]
    fn test_files_and_their_support_are_told_from_code() {
        for path in [
            "src/app.test.ts",
            "apps/web/__tests__/view.tsx",
            "MockClock.ts",
            "pkg/server_test.go",
            "src/FooTest.java",
            "ui/button.snap",
        ] {
            assert!(is_test(path), "{path}");
        }
        for path in [
            "src/app.ts",
            "Mockup.ts",
            "src/Latest.java",
            "tests/pnpm-lock.yaml",
            "test/api.generated.ts",
        ] {
            assert!(!is_test(path), "{path}");
        }
    }
}
