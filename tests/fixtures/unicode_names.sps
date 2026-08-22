* Unicode identifier real-file test fixture generator.
* Regenerate with:  pspp unicode_names.sps
* Exercises case-insensitive name matching over non-ASCII identifiers,
* which ASCII-only folding got wrong.
*
* SPSS derives a variable's 8-byte short name by UNICODE uppercasing
* the long name, so this file stores:
*
*   long name   type-2 short name       subtype 13
*   grün        GR\xc3\x9cN + 3 spaces  GRÜN=grün
*   straße      STRASSE + 1 space       STRASSE=straße
*
* `straße` is the load-bearing case: uppercasing it is full case
* mapping, not a per-character swap, so the short name is the 7-char
* STRASSE. Under ASCII-only folding neither short name could be looked
* up, so `variable_by_name(v.short_name())` did not round-trip.
*
* `café` and `cafe` are both declared, and must stay TWO variables:
* the rule is caseless, not accent-insensitive. A fold that collapsed
* them would be over-matching, which on the write side would reject a
* file SPSS accepts.
*
* The variable label on grün proves subtype 13 attached to the right
* variable rather than merely finding some variable.
* NOTE: the file's creation timestamp depends on generation time; tests
* must not assert on it.

DATA LIST FREE /grün (F8.0) straße (F8.0) café (F8.0) cafe (F8.0).
BEGIN DATA
1 2 3 4
END DATA.

VARIABLE LABELS grün 'umlaut name' straße 'eszett name'.

SAVE OUTFILE='unicode_names.sav'.
