* Variable-heavy profiling data generator for spss_sav.
*
* Regenerate with:  pspp wide.sps         (run from this directory)
* profile.sh rewrites the !vars and !rows counts below before running.
*
* The row-heavy files profile per-row decoding; this one profiles the
* dictionary. Thousands of variables means thousands of type-2 records,
* a subtype-13 entry for every one of them, and a schema build that has
* to reconcile the two -- which is where name matching, the folded
* lookup maps and the inability to seek past dictionary records all
* actually cost something. Rows are few on purpose.
*
* Both files carry names longer than the 8-byte short-name budget, so
* SPSS mangles the short names (MEASUREM, MEASUR_A, MEASUR_B, ...) and
* every variable needs its long name patched on from subtype 13.
*
*   wide_ascii.sav    ASCII identifiers, the common case
*   wide_unicode.sav  non-ASCII identifiers, where folding costs more
*
* The pair exists to price identifier folding: the ASCII path is a
* vectorized scan plus a lowercase copy, the non-ASCII path runs the
* full UAX #21 pipeline. Per name that is tens of nanoseconds against
* hundreds, invisible per row but multiplied by the variable count here.

DEFINE !vars() 2000 !ENDDEFINE.
DEFINE !rows() 200 !ENDDEFINE.

INPUT PROGRAM.
VECTOR measurement_variable_(!vars, F8.2).
LOOP #i = 1 TO !rows.
+ LOOP #j = 1 TO !vars.
+   COMPUTE measurement_variable_(#j) = #i * #j / 7.
+ END LOOP.
+ END CASE.
END LOOP.
END FILE.
END INPUT PROGRAM.

SAVE OUTFILE='data/wide_ascii.sav' /COMPRESSED.

INPUT PROGRAM.
VECTOR meßwert_variable_(!vars, F8.2).
LOOP #i = 1 TO !rows.
+ LOOP #j = 1 TO !vars.
+   COMPUTE meßwert_variable_(#j) = #i * #j / 7.
+ END LOOP.
+ END CASE.
END LOOP.
END FILE.
END INPUT PROGRAM.

SAVE OUTFILE='data/wide_unicode.sav' /COMPRESSED.
