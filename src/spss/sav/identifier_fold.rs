//! Case-insensitive matching of SPSS identifiers.
//!
//! Variable names and attribute names are SPSS *identifiers*, and the
//! PSPP manual states identifiers are not case-sensitive: `foobar`,
//! `Foobar` and `FOOBAR` are three spellings of one name. Deciding when
//! two spellings are the same name is therefore not a convenience —
//! extension records key off names the type-2 records spell differently,
//! so getting it wrong drops metadata or, for subtype 22, mistags a
//! cell as missing.
//!
//! The rule is Unicode UAX #21 **compatibility caseless matching**,
//! `NFKD(casefold(NFKD(casefold(NFD(x)))))`, which is what PSPP gets
//! from gnulib's `u8_casecmp` with `UNINORM_NFKD`. Measured against
//! PSPP 2.0, that means `straße` and `STRASSE` are one identifier, so
//! are the NFC and NFD spellings of `café`, and so are the `ﬁ` ligature
//! and `fi` — but `café` and `cafe` are **two**, because the rule is
//! caseless, not accent-insensitive.
//!
//! Two things this is deliberately not:
//!
//! - **Not `str::to_lowercase`.** That is a lowercase *mapping* rather
//!   than case folding, and it does not normalize. It gets ASCII,
//!   umlauts and final sigma right, then fails eszett, NFC-vs-NFD, the
//!   `ﬁ` ligature and compatibility digits.
//! - **Not locale-tailored collation.** Folding here is
//!   locale-independent, matching PSPP: `ıd` and `ID` stay distinct
//!   rather than colliding under Turkish rules.
//!
//! Exact parity with a given PSPP build is unattainable, because PSPP's
//! answer depends on the libunistring version on the user's machine
//! while this depends on the tables in [`caseless`] and
//! [`unicode_normalization`]. Conforming to UAX #21 is the achievable
//! goal, and it is what PSPP is approximating too.

use caseless::Caseless;
use unicode_normalization::UnicodeNormalization;

/// The folded form of `name`, for use as a lookup key.
///
/// Two identifiers are the same exactly when their folded forms are
/// equal, so this is interchangeable with [`matches`] — it is the same
/// pipeline, collected instead of compared. Prefer this wherever a name
/// is looked up more than once: folding every candidate once and then
/// folding only the query turns an n×m scan into n+m folds.
///
/// The folded form is **not** a display name. It is lowercased and
/// compatibility-decomposed, so `STRASSE` and `a⁵` fold to `strasse`
/// and `a5`, neither of which any record spelled that way.
#[must_use]
pub(crate) fn fold(name: &str) -> String {
    // Folding is `to_ascii_lowercase` on ASCII: case folding agrees with
    // lowercasing there, and both normalization forms leave ASCII alone.
    // Almost every real identifier is ASCII, so this is the path that
    // matters. `is_ascii` is a linear scan, but a vectorized one — under
    // a nanosecond for a name-length string, against the hundreds the
    // pipeline below costs for the same input. The allocation dominates
    // what is left.
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    name.chars()
        .nfd()
        .default_case_fold()
        .nfkd()
        .default_case_fold()
        .nfkd()
        .collect()
}

/// Whether `left` and `right` are two spellings of one identifier.
///
/// Allocates nothing, so this is the right choice where a name is
/// compared against a handful of candidates — the attributes of one
/// variable, say. Where the candidate set is a whole dictionary, key it
/// with [`fold`] instead: a non-ASCII comparison runs the whole pipeline
/// on both sides, which costs microseconds at name lengths and so goes
/// quadratic fast.
#[must_use]
pub(crate) fn matches(left: &str, right: &str) -> bool {
    // Two linear scans that cannot short-circuit, in front of a path
    // that could — and still far ahead of it, because one character of
    // that pipeline costs more than both scans together.
    if left.is_ascii() && right.is_ascii() {
        return left.eq_ignore_ascii_case(right);
    }
    caseless::compatibility_caseless_match_str(left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every case in this table was measured against PSPP 2.0 by
    /// declaring both names in one `DATA LIST` and seeing whether PSPP
    /// rejected the second as a duplicate. `true` means PSPP collided
    /// them, i.e. they are one identifier.
    const PSPP_CASES: &[(&str, &str, &str, bool)] = &[
        ("ascii", "abc", "ABC", true),
        ("umlaut", "grün", "GRÜN", true),
        ("eszett folds fully", "straße", "STRASSE", true),
        ("NFC vs NFD", "caf\u{e9}", "cafe\u{301}", true),
        ("final sigma", "\u{3c3}o\u{3c2}", "\u{3a3}O\u{3a3}", true),
        ("no Turkish tailoring", "\u{131}d", "ID", false),
        (
            "Asomtavruli vs Mkhedruli",
            "\u{10d0}\u{10d1}",
            "\u{10a0}\u{10a1}",
            false,
        ),
        (
            "Mkhedruli vs Mtavruli",
            "\u{10d0}\u{10d1}",
            "\u{1c90}\u{1c91}",
            true,
        ),
        (
            "Cherokee case pairs",
            "\u{13a0}\u{13a1}",
            "\u{ab70}\u{ab71}",
            true,
        ),
        ("fi ligature is NFKD", "\u{fb01}x", "fix", true),
        ("superscript digit is NFKD", "a\u{2075}", "a5", true),
        ("caseless, not accent-insensitive", "café", "cafe", false),
    ];

    #[test]
    fn matches_agrees_with_pspp() {
        for (label, left, right, expected) in PSPP_CASES {
            assert_eq!(
                matches(left, right),
                *expected,
                "{label}: matches({left:?}, {right:?})"
            );
        }
    }

    /// `fold` is only a valid substitute for `matches` if it agrees with
    /// it everywhere, which is what lets the lookup sites key by it.
    #[test]
    fn fold_keys_agree_with_pspp() {
        for (label, left, right, expected) in PSPP_CASES {
            assert_eq!(
                fold(left) == fold(right),
                *expected,
                "{label}: fold({left:?}) vs fold({right:?})"
            );
        }
    }

    /// The ASCII fast path in each function has to be indistinguishable
    /// from the general one, or matching would depend on whether a name
    /// happened to be ASCII.
    #[test]
    fn ascii_fast_paths_agree_with_the_general_paths() {
        let names = [
            "", "a", "A", "abc", "ABC", "AbC", "var_1", "VAR_1", "q1", "Q1", "_x", "x9",
        ];
        for name in names {
            assert!(
                name.is_ascii(),
                "{name:?} was meant to exercise the fast path"
            );
            let general: String = name
                .chars()
                .nfd()
                .default_case_fold()
                .nfkd()
                .default_case_fold()
                .nfkd()
                .collect();
            assert_eq!(fold(name), general, "fold({name:?})");
            for other in names {
                assert_eq!(
                    matches(name, other),
                    caseless::compatibility_caseless_match_str(name, other),
                    "matches({name:?}, {other:?})"
                );
            }
        }
    }

    /// The short names PSPP writes for non-ASCII variables, which is
    /// where ASCII-only folding used to fail: `variable_by_name` could
    /// not find a variable by the short name the same crate reported.
    #[test]
    fn pspp_short_names_match_their_long_names() {
        assert!(matches("GRÜN", "grün"));
        assert!(matches("STRASSE", "straße"));
        assert_eq!(fold("GRÜN"), fold("grün"));
        assert_eq!(fold("STRASSE"), fold("straße"));
    }

    #[test]
    fn folding_is_idempotent() {
        for (_, left, right, _) in PSPP_CASES {
            for name in [left, right] {
                assert_eq!(fold(&fold(name)), fold(name), "fold(fold({name:?}))");
            }
        }
    }

    #[test]
    fn distinct_names_stay_distinct() {
        assert!(!matches("age", "sex"));
        assert!(!matches("q1", "q2"));
        assert!(!matches("", "x"));
        assert!(matches("", ""));
    }
}
