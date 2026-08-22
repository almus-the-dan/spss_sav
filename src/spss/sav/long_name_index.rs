//! Resolving a very long string's declared missing values across the
//! two extension records that describe them.
//!
//! Subtype 22 carries the missing values of a very long string, because
//! an eight-byte type-2 record slot cannot hold a key for a 300-wide
//! variable. It keys them by **long** name. The layout builder knows
//! variables by their **short** name, and subtype 13 is the only record
//! that maps one to the other. So resolving one variable's values is
//! two hops, and both of them match names case-insensitively.

use std::collections::HashMap;

use crate::spss::sav::identifier_fold;

/// Subtypes 13 and 22, folded once so resolving a variable is two map
/// lookups rather than two scans.
///
/// Both sides grow with the variable count, so folding per comparison
/// would be quadratic in it; folding each name once on the way in is
/// linear.
///
/// The two hops stay **separate** rather than being pre-composed into a
/// short-name-to-values map. Composing them would change what a
/// self-contradictory file resolves to: if subtype 13 renames `S` to `L`
/// while subtype 22 names `S` rather than `L`, the two-hop lookup finds
/// nothing, which is what the scan this replaced did. A pre-composed map
/// would find `S`'s values instead, inventing missing values the file
/// does not coherently declare.
#[derive(Debug)]
pub(crate) struct LongNameIndex<'a> {
    /// Folded short name to the long name subtype 13 gave it.
    long_by_short: HashMap<String, &'a str>,
    /// Folded long name to the values subtype 22 gave it.
    values_by_long: HashMap<String, &'a [Box<[u8]>]>,
}

impl<'a> LongNameIndex<'a> {
    /// Folds subtype 13's name map and subtype 22's value map for
    /// lookup.
    ///
    /// The first entry wins in each, matching the scans this replaced —
    /// a file naming one variable twice resolves the way a sequential
    /// search would.
    pub fn build(
        long_names: &'a [(String, String)],
        long_missing_values: &'a [(String, Vec<Box<[u8]>>)],
    ) -> Self {
        let mut long_by_short = HashMap::with_capacity(long_names.len());
        for (short, long) in long_names {
            let folded = identifier_fold::fold(short);
            long_by_short.entry(folded).or_insert(long.as_str());
        }
        let mut values_by_long = HashMap::with_capacity(long_missing_values.len());
        for (name, values) in long_missing_values {
            let folded = identifier_fold::fold(name);
            values_by_long.entry(folded).or_insert(values.as_slice());
        }
        Self {
            long_by_short,
            values_by_long,
        }
    }

    /// Subtype 22's values for the variable whose *short* name is
    /// `short_name`, translating through subtype 13.
    ///
    /// A variable subtype 13 never renamed is known by its short name,
    /// which is then also the name subtype 22 would have used — so the
    /// short name is tried directly rather than the lookup failing.
    #[must_use]
    pub fn missing_values_for(&self, short_name: &str) -> Option<Vec<Box<[u8]>>> {
        let folded_short = identifier_fold::fold(short_name);
        let long_name = self.long_by_short.get(&folded_short).copied();
        // Reuse the short name's folded form when subtype 13 said
        // nothing, rather than folding the same string twice.
        let folded_long = long_name.map_or(folded_short, identifier_fold::fold);
        self.values_by_long
            .get(&folded_long)
            .map(|values| values.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(bytes: &[&str]) -> Vec<Box<[u8]>> {
        bytes
            .iter()
            .map(|value| value.as_bytes().to_vec().into_boxed_slice())
            .collect()
    }

    fn named(name: &str, entries: &[&str]) -> (String, Vec<Box<[u8]>>) {
        (name.to_owned(), values(entries))
    }

    fn renamed(short: &str, long: &str) -> (String, String) {
        (short.to_owned(), long.to_owned())
    }

    #[test]
    fn a_renamed_variable_resolves_through_its_long_name() {
        let long_names = [renamed("LONGSTR", "longstr")];
        let missing = [named("longstr", &["absent"])];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(
            index.missing_values_for("LONGSTR"),
            Some(values(&["absent"]))
        );
    }

    /// A variable subtype 13 never renamed is known by its short name,
    /// which is then the name subtype 22 used too.
    #[test]
    fn an_unrenamed_variable_resolves_by_its_short_name() {
        let long_names: [(String, String); 0] = [];
        let missing = [named("PLAIN", &["absent"])];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(index.missing_values_for("PLAIN"), Some(values(&["absent"])));
    }

    /// Both hops fold, so the case each record chose does not matter.
    #[test]
    fn both_hops_match_case_insensitively() {
        let long_names = [renamed("LONGSTR", "LongStr")];
        let missing = [named("longstr", &["absent"])];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(
            index.missing_values_for("longstr"),
            Some(values(&["absent"]))
        );
        assert_eq!(
            index.missing_values_for("LoNgStR"),
            Some(values(&["absent"]))
        );
    }

    /// SPSS uppercases short names with Unicode rules, so `straße` is
    /// stored as `STRASSE` — which ASCII-only folding could not match.
    #[test]
    fn non_ascii_names_match_across_both_hops() {
        let long_names = [renamed("STRASSE", "straße"), renamed("GRÜN", "grün")];
        let missing = [named("straße", &["absent"]), named("GRÜN", &["missing"])];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(
            index.missing_values_for("STRASSE"),
            Some(values(&["absent"])),
            "eszett folds to ss"
        );
        assert_eq!(
            index.missing_values_for("grün"),
            Some(values(&["missing"])),
            "subtype 22 spelled the name in a different case"
        );
    }

    /// The reason the two hops are not pre-composed. Subtype 13 renames
    /// `S` to `L`, but subtype 22 names `S` — so nothing coherently
    /// declares values for `S`, and none are reported. A map keyed
    /// straight from short name to values would wrongly find them.
    #[test]
    fn a_self_contradictory_file_resolves_to_nothing() {
        let long_names = [renamed("SHORT", "the_long_name")];
        let missing = [named("SHORT", &["absent"])];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(index.missing_values_for("SHORT"), None);
    }

    #[test]
    fn the_first_entry_wins_on_a_duplicated_name() {
        let long_names = [renamed("DUP", "first"), renamed("DUP", "second")];
        let missing = [named("first", &["won"]), named("second", &["lost"])];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(index.missing_values_for("DUP"), Some(values(&["won"])));
    }

    #[test]
    fn a_duplicated_value_record_keeps_its_first_entry() {
        let long_names: [(String, String); 0] = [];
        let missing = [named("VAR", &["won"]), named("VAR", &["lost"])];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(index.missing_values_for("VAR"), Some(values(&["won"])));
    }

    #[test]
    fn an_unknown_name_resolves_to_nothing() {
        let long_names = [renamed("LONGSTR", "longstr")];
        let missing = [named("longstr", &["absent"])];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(index.missing_values_for("OTHER"), None);
    }

    /// A file with neither record — the overwhelmingly common case —
    /// reports nothing rather than tripping over an empty map.
    #[test]
    fn an_empty_index_resolves_to_nothing() {
        let long_names: [(String, String); 0] = [];
        let missing: [(String, Vec<Box<[u8]>>); 0] = [];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(index.missing_values_for("ANYTHING"), None);
    }

    /// Subtype 13 renamed the variable but subtype 22 said nothing about
    /// it, which is what every very long string without declared missing
    /// values looks like.
    #[test]
    fn a_renamed_variable_with_no_declared_values_resolves_to_nothing() {
        let long_names = [renamed("LONGSTR", "longstr")];
        let missing: [(String, Vec<Box<[u8]>>); 0] = [];
        let index = LongNameIndex::build(&long_names, &missing);

        assert_eq!(index.missing_values_for("LONGSTR"), None);
    }
}
