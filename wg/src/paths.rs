//! Repo-relative paths from untrusted output: relative, normalized, UTF-8, no `..`, not `.git/`.

/// Validates a repo-relative path an agent named and returns it normalized (no `./`, no `//`).
pub fn repo_path(s: &str) -> Result<String, String> {
    let bad = |why: &str| Err(format!("path {:?} {why}", crate::ids::truncate(s, 80)));
    if s.is_empty() || s.len() > 512 {
        return bad("must be 1-512 bytes");
    }
    if s.starts_with('/') || s.starts_with('~') || s.contains('\\') {
        return bad("must be relative to the repo root");
    }
    if s.chars().any(char::is_control) {
        return bad("has control characters");
    }
    let parts: Vec<&str> = s
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.is_empty() {
        return bad("names no file");
    }
    if parts.contains(&"..") {
        return bad("must not contain ..");
    }
    if parts[0] == ".git" {
        return bad("must not be under .git/");
    }
    let mut out = parts.join("/");
    if s.ends_with('/') {
        out.push('/');
    }
    Ok(out)
}

/// Whether a normalized repo path is a test file: under a `tests/`, `test/`, `__tests__/` or
/// `spec/` directory, or named like `*_test.*`, `test_*.*`, `*.test.*`, `*.spec.*` or `*_spec.*`.
/// A proof unit may write only these, so its check can't pass by changing the code under test.
pub fn is_test_path(p: &str) -> bool {
    let parts: Vec<&str> = p.split('/').collect();
    let Some((file, dirs)) = parts.split_last() else {
        return false;
    };
    if dirs
        .iter()
        .any(|d| matches!(*d, "tests" | "test" | "__tests__" | "spec"))
    {
        return true;
    }
    let stem = file.split('.').next().unwrap_or("");
    let has_ext = file.contains('.');
    has_ext
        && (stem.ends_with("_test")
            || stem.starts_with("test_")
            || stem.ends_with("_spec")
            || file.contains(".test.")
            || file.contains(".spec."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_paths_are_relative_normalized_and_outside_git() {
        assert_eq!(repo_path("./src//a.js"), Ok("src/a.js".into()));
        assert_eq!(repo_path("docs/"), Ok("docs/".into()));
        for bad in [
            "",
            "/etc/passwd",
            "~/.ssh/id",
            "a/../../b",
            ".git/config",
            "a\\b",
            ".",
            "a\nb",
        ] {
            assert!(repo_path(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn test_paths_are_recognized_by_directory_or_name() {
        for p in [
            "tests/flow.rs",
            "wg/tests/a.rs",
            "src/__tests__/x.js",
            "pkg/foo_test.go",
            "test_foo.py",
            "a/b.test.ts",
            "a/b.spec.js",
            "lib/x_spec.rb",
        ] {
            assert!(is_test_path(p), "{p}");
        }
        for p in [
            "src/lib.rs",
            "testing.md",
            "src/contest.rs",
            "tests",
            "test_",
            "latest/x.rs",
        ] {
            assert!(!is_test_path(p), "{p}");
        }
    }
}
