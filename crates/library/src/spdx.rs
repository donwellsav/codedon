//! SPDX expression parsing and the product's licence allow-list.
//!
//! The old product's policy (`manifest.json.license_policy` + `tools/test_licence_policy.py`'s
//! 16 cases) is preserved here as first-party code:
//!
//! * **OR is a choice**: an expression is permitted when *any* branch is permitted;
//! * **AND is an obligation**: every branch must be permitted;
//! * **WITH needs an allowed exception**;
//! * unparseable expressions are refused;
//! * `LicenseRef-*` is not permissive, `GPL-2.0+` is not permissive, and `NOASSERTION` is refused
//!   with the record's note (the copy/licence-bundle paths never invent a notice).
//!
//! The parser is a small recursive-descent implementation of the SPDX 2.x licence-expression
//! grammar subset the library's data uses. It is deliberately first-party (research §8.2): the
//! policy — the allow-list and the OR/AND/WITH semantics — is product policy, and a dependency
//! would not decide it. The 16-case suite is ported from the old tool's cases in
//! `tests/licence_policy.rs`.

use crate::model::LicenceDecision;

/// The permissive licence identifiers the product accepts for copied payloads.
///
/// The same list as research §8.2: MIT, Apache-2.0, BSD-2/3-Clause, ISC, 0BSD, Zlib, CC0-1.0,
/// BSL-1.0, Unlicense, Unicode-3.0. (The report's embedded fonts are a separate, written
/// exception with their own notices; they never travel through this list.)
pub const ALLOWED: [&str; 11] = [
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "0BSD",
    "Zlib",
    "CC0-1.0",
    "BSL-1.0",
    "Unlicense",
    "Unicode-3.0",
];

/// The `WITH` exceptions the product accepts. None are recorded in the 322 entries today; the
/// vocabulary exists so a future record cannot silently pass an arbitrary exception.
pub const ALLOWED_EXCEPTIONS: [&str; 2] = ["LLVM-exception", "OpenSSL-exception"];

/// The recorded value for "no licence file shipped".
pub const NOASSERTION: &str = "NOASSERTION";

/// The default note when a record is NOASSERTION but the generator omitted one.
pub const NO_LICENCE_NOTE: &str =
    "upstream repository has no root licence file; not cleared for reuse";

/// A parsed SPDX expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// A licence identifier (with or without the `+` suffix).
    Licence {
        /// The identifier, as written.
        id: String,
        /// True when the expression used the legacy `+` suffix (`GPL-2.0+`).
        plus: bool,
    },
    /// `licence WITH exception`.
    With {
        /// The licence.
        licence: Box<Expr>,
        /// The exception identifier.
        exception: String,
    },
    /// `left AND right`.
    And(Box<Expr>, Box<Expr>),
    /// `left OR right`.
    Or(Box<Expr>, Box<Expr>),
}

/// Why an expression is not parseable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpdxError {
    /// The expression is empty.
    #[error("the licence expression is empty")]
    Empty,
    /// A token is not valid in the grammar.
    #[error("invalid token {token:?} in the licence expression")]
    InvalidToken {
        /// The offending token.
        token: String,
    },
    /// The expression ended before a complete parse.
    #[error("the licence expression is incomplete")]
    Incomplete,
    /// An operator was missing between two operands.
    #[error("expected an operator in the licence expression")]
    ExpectedOperator,
    /// Trailing tokens follow a complete expression.
    #[error("trailing tokens after the licence expression: {0}")]
    Trailing(String),
}

/// Parse an SPDX licence expression (the subset the library's data uses).
pub fn parse(expression: &str) -> Result<Expr, SpdxError> {
    let tokens = tokenize(expression)?;
    if tokens.is_empty() {
        return Err(SpdxError::Empty);
    }
    let mut parser = Parser { tokens, at: 0 };
    let expr = parser.parse_or()?;
    if let Some(token) = parser.peek() {
        return Err(SpdxError::Trailing(token.clone()));
    }
    Ok(expr)
}

fn tokenize(expression: &str) -> Result<Vec<String>, SpdxError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let push = |current: &mut String, tokens: &mut Vec<String>| {
        if !current.is_empty() {
            tokens.push(std::mem::take(current));
        }
    };
    for character in expression.chars() {
        match character {
            '(' | ')' => {
                push(&mut current, &mut tokens);
                tokens.push(character.to_string());
            }
            character if character.is_whitespace() => push(&mut current, &mut tokens),
            character if character.is_ascii_alphanumeric() || ".-+:".contains(character) => {
                current.push(character);
            }
            other => {
                return Err(SpdxError::InvalidToken {
                    token: other.to_string(),
                });
            }
        }
    }
    push(&mut current, &mut tokens);
    Ok(tokens)
}

struct Parser {
    tokens: Vec<String>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&String> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<String> {
        let token = self.tokens.get(self.at).cloned()?;
        self.at += 1;
        Some(token)
    }

    fn parse_or(&mut self) -> Result<Expr, SpdxError> {
        let mut left = self.parse_and()?;
        while self
            .peek()
            .is_some_and(|token| token.eq_ignore_ascii_case("OR"))
        {
            self.at += 1;
            let right = self.parse_and()?;
            left = Expr::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, SpdxError> {
        let mut left = self.parse_with()?;
        while self
            .peek()
            .is_some_and(|token| token.eq_ignore_ascii_case("AND"))
        {
            self.at += 1;
            let right = self.parse_with()?;
            left = Expr::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_with(&mut self) -> Result<Expr, SpdxError> {
        let licence = self.parse_primary()?;
        if self
            .peek()
            .is_some_and(|token| token.eq_ignore_ascii_case("WITH"))
        {
            self.at += 1;
            let exception = self.next().ok_or(SpdxError::Incomplete)?;
            return Ok(Expr::With {
                licence: Box::new(licence),
                exception,
            });
        }
        Ok(licence)
    }

    fn parse_primary(&mut self) -> Result<Expr, SpdxError> {
        let token = self.next().ok_or(SpdxError::Incomplete)?;
        if token == "(" {
            let inner = self.parse_or()?;
            match self.next() {
                Some(close) if close == ")" => Ok(inner),
                _ => Err(SpdxError::Incomplete),
            }
        } else if token == ")" {
            Err(SpdxError::Incomplete)
        } else if token.eq_ignore_ascii_case("AND")
            || token.eq_ignore_ascii_case("OR")
            || token.eq_ignore_ascii_case("WITH")
        {
            Err(SpdxError::ExpectedOperator)
        } else {
            let (id, plus) = match token.strip_suffix('+') {
                Some(stem) => (stem.to_string(), true),
                None => (token, false),
            };
            if id.is_empty() {
                return Err(SpdxError::Incomplete);
            }
            Ok(Expr::Licence { id, plus })
        }
    }
}

/// The evaluation of one expression against the allow-list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluation {
    /// Whether the expression is permitted.
    pub permitted: bool,
    /// The allow-listed atoms that made it acceptable (empty when refused).
    pub permitted_by: Vec<String>,
    /// Why it was refused.
    pub reason: Option<String>,
}

impl Evaluation {
    fn refuse(reason: impl Into<String>) -> Self {
        Self {
            permitted: false,
            permitted_by: Vec::new(),
            reason: Some(reason.into()),
        }
    }

    fn allow(atom: String) -> Self {
        Self {
            permitted: true,
            permitted_by: vec![atom],
            reason: None,
        }
    }
}

/// Evaluate a parsed expression against [`ALLOWED`] / [`ALLOWED_EXCEPTIONS`].
#[must_use]
pub fn evaluate(expression: &Expr) -> Evaluation {
    match expression {
        Expr::Licence { id, plus } => {
            if *plus {
                Evaluation::refuse(format!("legacy `+` suffix is not permissive: {id}+"))
            } else if id.starts_with("LicenseRef-") || id.starts_with("DocumentRef-") {
                Evaluation::refuse(format!("LicenseRef/DocumentRef is not permissive: {id}"))
            } else if ALLOWED.contains(&id.as_str()) {
                Evaluation::allow(id.clone())
            } else {
                Evaluation::refuse(format!("licence not on the allow-list: {id}"))
            }
        }
        Expr::With { licence, exception } => {
            let inner = evaluate(licence);
            if !inner.permitted {
                return inner;
            }
            if !ALLOWED_EXCEPTIONS.contains(&exception.as_str()) {
                return Evaluation::refuse(format!(
                    "licence exception is not allowed: {exception}"
                ));
            }
            inner
        }
        Expr::And(left, right) => {
            let left = evaluate(left);
            let right = evaluate(right);
            if !left.permitted {
                return left;
            }
            if !right.permitted {
                return right;
            }
            Evaluation {
                permitted: true,
                permitted_by: left
                    .permitted_by
                    .into_iter()
                    .chain(right.permitted_by)
                    .collect(),
                reason: None,
            }
        }
        Expr::Or(left, right) => {
            let left = evaluate(left);
            if left.permitted {
                return left;
            }
            evaluate(right)
        }
    }
}

/// The policy decision for one recorded licence value.
///
/// `NOASSERTION` is refused with the record's note; an unparseable expression is refused; a parsed
/// expression follows OR/AND/WITH semantics. This is the gate every write path (copy, licence
/// bundle) calls before touching the filesystem.
#[must_use]
pub fn decide(license: &str, note: Option<&str>) -> LicenceDecision {
    if license == NOASSERTION {
        return LicenceDecision {
            permitted: false,
            expression: license.to_string(),
            reason: Some(note.unwrap_or(NO_LICENCE_NOTE).to_string()),
            permitted_by: Vec::new(),
        };
    }
    match parse(license) {
        Err(error) => LicenceDecision {
            permitted: false,
            expression: license.to_string(),
            reason: Some(format!("unparseable licence expression: {error}")),
            permitted_by: Vec::new(),
        },
        Ok(expression) => {
            let evaluation = evaluate(&expression);
            LicenceDecision {
                permitted: evaluation.permitted,
                expression: license.to_string(),
                reason: evaluation.reason,
                permitted_by: evaluation.permitted_by,
            }
        }
    }
}

/// True when the record is the recorded NOASSERTION value.
#[must_use]
pub fn is_noassertion(license: &str) -> bool {
    license == NOASSERTION
}

#[cfg(test)]
mod tests {
    use super::{Expr, decide, evaluate, parse};

    #[test]
    fn or_is_a_choice() {
        let expression = parse("MIT OR Apache-2.0").expect("parse");
        let evaluation = evaluate(&expression);
        assert!(evaluation.permitted);
        assert_eq!(evaluation.permitted_by, vec!["MIT"]);
    }

    #[test]
    fn and_is_an_obligation() {
        let gt = parse("MIT AND GPL-3.0-only").expect("parse");
        assert!(!evaluate(&gt).permitted);
        let ok = parse("MIT AND Apache-2.0").expect("parse");
        let evaluation = evaluate(&ok);
        assert!(evaluation.permitted);
        assert_eq!(evaluation.permitted_by, vec!["MIT", "Apache-2.0"]);
    }

    #[test]
    fn with_needs_an_allowed_exception() {
        let allowed = parse("Apache-2.0 WITH LLVM-exception").expect("parse");
        assert!(evaluate(&allowed).permitted);
        let refused = parse("Apache-2.0 WITH Classpath-exception-2.0").expect("parse");
        assert!(!evaluate(&refused).permitted);
    }

    #[test]
    fn precedence_and_parentheses() {
        // AND binds tighter than OR: `MIT AND GPL-3.0-only OR Apache-2.0` parses as
        // `(MIT AND GPL-3.0-only) OR Apache-2.0`, so the OR's right branch permits it.
        let expression = parse("MIT AND GPL-3.0-only OR Apache-2.0").expect("parse");
        assert!(matches!(expression, Expr::Or(_, _)));
        assert!(evaluate(&expression).permitted);
        let parenthesised = parse("MIT AND (GPL-3.0-only OR Apache-2.0)").expect("parse");
        assert!(evaluate(&parenthesised).permitted);
    }

    #[test]
    fn noassertion_is_refused_with_its_note() {
        let decision = decide("NOASSERTION", Some("no licence file ships"));
        assert!(!decision.permitted);
        assert_eq!(decision.reason.as_deref(), Some("no licence file ships"));
    }

    #[test]
    fn unparseable_is_refused() {
        assert!(!decide("MIT OR", None).permitted);
        assert!(!decide("", None).permitted);
        assert!(!decide("MIT $ Apache-2.0", None).permitted);
    }

    #[test]
    fn licenseref_and_plus_are_not_permissive() {
        assert!(!decide("LicenseRef-Proprietary", None).permitted);
        assert!(!decide("GPL-2.0+", None).permitted);
        assert!(!decide("MIT+", None).permitted);
    }
}
