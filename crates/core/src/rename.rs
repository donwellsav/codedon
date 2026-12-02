//! Bulk-rename planning: pure name validation and the swap-safe step plan (no I/O).
//!
//! Ported from the previous repository's `engine/src/rename.rs`, which was itself adapted from
//! **rustyfiles** `crates/rf-core/src/rename.rs` (MIT, © 2026 Özer Güzel; architecture §11.1 #7).
//! Only the pieces a bulk-rename operation needs are vendored: validation of a requested new name
//! and the ordering of the moves. The step-5 wire contract has a single-file `POST /v1/files/rename`
//! (which does its own boundary checks); this module is the pure engine a step-6/7 batch rename
//! reuses, and it is tested against a simulated folder so the swap/cycle logic is proven without
//! touching a filesystem.
//!
//! The rules are deliberately the *Windows* rules on every platform: a name the product accepts must
//! be representable on every platform it ships to, and the previous implementation's bug class
//! (a name that only fails later, on the other OS) is what this validation prevents.

use std::collections::HashSet;

/// Why one requested new name is refused. `as_str()` is the stable per-item taxonomy string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameError {
    /// The name is empty or whitespace.
    Empty,
    /// `< > : " / \ | ? *` or a control character.
    InvalidChars,
    /// The name ends with a dot or a space (Win32 silently strips both).
    TrailingDotSpace,
    /// A reserved device name (`CON`, `NUL`, `COM1`, …), with or without an extension.
    Reserved,
    /// Longer than 255 characters.
    TooLong,
}

impl RenameError {
    /// The stable status string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::InvalidChars => "invalid_chars",
            Self::TrailingDotSpace => "trailing_dot_space",
            Self::Reserved => "reserved",
            Self::TooLong => "too_long",
        }
    }

    /// A human message.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::Empty => "the name is empty",
            Self::InvalidChars => "invalid character: < > : \" / \\ | ? * or a control character",
            Self::TrailingDotSpace => "the name cannot end with a dot or a space",
            Self::Reserved => "reserved Windows device name",
            Self::TooLong => "the name is longer than 255 characters",
        }
    }
}

impl std::fmt::Display for RenameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for RenameError {}

const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Validate one entry name against the Windows rules (every platform: see the module docs).
pub fn validate(name: &str) -> Result<(), RenameError> {
    if name.trim().is_empty() {
        return Err(RenameError::Empty);
    }
    if name == "." || name == ".." {
        return Err(RenameError::InvalidChars);
    }
    if name.chars().any(|character| {
        matches!(
            character,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
        ) || (character as u32) < 32
    }) {
        return Err(RenameError::InvalidChars);
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(RenameError::TrailingDotSpace);
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    if RESERVED.contains(&base.as_str()) {
        return Err(RenameError::Reserved);
    }
    if name.chars().count() > 255 {
        return Err(RenameError::TooLong);
    }
    Ok(())
}

/// One rename inside a single folder (names only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The current name.
    pub from: String,
    /// The requested name (or a temporary name in the first phase).
    pub to: String,
}

/// Turn `(old, new)` pairs into an ordered, swap-safe list of renames.
///
/// Every pair whose target equals another batch member's current name goes through a temporary name
/// (`temporary(index)`, which the caller must guarantee does not exist in the folder): first all
/// moves-out, then the plain moves, then all moves-in. Unchanged pairs are skipped; case-only
/// renames go direct (on a case-insensitive volume they rename in place).
///
/// The caller executes the steps in order; a step whose `from` no longer exists is a validation
/// failure of the plan's preconditions, not a reason to continue.
#[must_use]
pub fn plan(pairs: &[(String, String)], mut temporary: impl FnMut(usize) -> String) -> Vec<Step> {
    let changed: Vec<(usize, &(String, String))> = pairs
        .iter()
        .enumerate()
        .filter(|(_, (old, new))| old != new)
        .collect();
    let olds: HashSet<String> = changed
        .iter()
        .map(|(_, (old, _))| old.to_lowercase())
        .collect();
    let (mut out, mut direct, mut back) = (Vec::new(), Vec::new(), Vec::new());
    for (index, (old, new)) in changed {
        let case_only = old.to_lowercase() == new.to_lowercase();
        if !case_only && olds.contains(&new.to_lowercase()) {
            let temporary = temporary(index);
            out.push(Step {
                from: old.clone(),
                to: temporary.clone(),
            });
            back.push(Step {
                from: temporary,
                to: new.clone(),
            });
        } else {
            direct.push(Step {
                from: old.clone(),
                to: new.clone(),
            });
        }
    }
    out.extend(direct);
    out.extend(back);
    out
}

#[cfg(test)]
mod tests {
    use super::{RenameError, Step, plan, validate};
    use std::collections::{HashMap, HashSet};

    fn step(from: &str, to: &str) -> Step {
        Step {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn names_are_validated_with_the_windows_rules() {
        assert_eq!(validate("notes.md"), Ok(()));
        assert_eq!(validate("  "), Err(RenameError::Empty));
        assert_eq!(validate(".."), Err(RenameError::InvalidChars));
        assert_eq!(validate("a/b"), Err(RenameError::InvalidChars));
        assert_eq!(validate("a\\b"), Err(RenameError::InvalidChars));
        assert_eq!(validate("what?"), Err(RenameError::InvalidChars));
        assert_eq!(validate("a:b"), Err(RenameError::InvalidChars));
        assert_eq!(validate("a\u{1}b"), Err(RenameError::InvalidChars));
        assert_eq!(validate("a."), Err(RenameError::TrailingDotSpace));
        assert_eq!(validate("a "), Err(RenameError::TrailingDotSpace));
        assert_eq!(validate("CON"), Err(RenameError::Reserved));
        assert_eq!(validate("nul.txt"), Err(RenameError::Reserved));
        assert_eq!(validate("console"), Ok(()));
        assert_eq!(validate(&"x".repeat(256)), Err(RenameError::TooLong));
        assert_eq!(validate(&"x".repeat(255)), Ok(()));
        for error in [
            RenameError::Empty,
            RenameError::InvalidChars,
            RenameError::TrailingDotSpace,
            RenameError::Reserved,
            RenameError::TooLong,
        ] {
            assert!(!error.as_str().is_empty());
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn a_swap_goes_through_temporary_names() {
        let pairs = vec![
            ("a".to_string(), "b".to_string()),
            ("b".to_string(), "a".to_string()),
        ];
        let steps = plan(&pairs, |index| format!("~tmp{index}"));
        assert_eq!(
            steps,
            vec![
                step("a", "~tmp0"),
                step("b", "~tmp1"),
                step("~tmp0", "b"),
                step("~tmp1", "a"),
            ]
        );
    }

    #[test]
    fn a_cycle_is_ordered_and_executes_on_a_simulated_folder() {
        let pairs: Vec<(String, String)> = ["a", "b", "c"]
            .iter()
            .map(|name| {
                let next = match *name {
                    "a" => "b",
                    "b" => "c",
                    _ => "a",
                };
                (name.to_string(), next.to_string())
            })
            .collect();
        let mut files: HashMap<String, u32> = [
            ("a".to_string(), 1_u32),
            ("b".to_string(), 2),
            ("c".to_string(), 3),
        ]
        .into_iter()
        .collect();
        for (index, step) in plan(&pairs, |index| format!("~tmp{index}"))
            .iter()
            .enumerate()
        {
            let value = files
                .remove(&step.from)
                .unwrap_or_else(|| panic!("step {index}: {} missing", step.from));
            assert!(
                !files.contains_key(&step.to),
                "step {index}: {} already exists",
                step.to
            );
            files.insert(step.to.clone(), value);
        }
        assert_eq!(files.get("b"), Some(&1));
        assert_eq!(files.get("c"), Some(&2));
        assert_eq!(files.get("a"), Some(&3));
    }

    #[test]
    fn chains_mixed_moves_and_unchanged_rows_are_executable() {
        let pairs = vec![
            ("a".to_string(), "b".to_string()),
            ("b".to_string(), "c".to_string()),
            ("x".into(), "y".into()),
            ("same".into(), "same".into()),
        ];
        let steps = plan(&pairs, |index| format!("~t{index}"));
        let mut files: HashSet<String> = ["a", "b", "x", "same"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        for step in steps {
            assert!(files.remove(&step.from), "missing {}", step.from);
            assert!(files.insert(step.to.clone()), "overwrite {}", step.to);
        }
        let want: HashSet<String> = ["b", "c", "y", "same"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        assert_eq!(files, want);
    }

    #[test]
    fn case_only_and_unchanged_pairs_go_direct() {
        assert_eq!(
            plan(&[("a.txt".into(), "A.txt".into())], |index| format!(
                "~t{index}"
            )),
            vec![step("a.txt", "A.txt")]
        );
        assert!(
            plan(&[("same".into(), "same".into())], |index| format!(
                "~t{index}"
            ))
            .is_empty()
        );
    }
}
