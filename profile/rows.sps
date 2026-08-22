* Row-heavy profiling data generator for spss_sav.
*
* Regenerate with:  pspp rows.sps        (run from this directory)
* profile.sh rewrites the !rows and !vlsrows counts below before running,
* so the values here are only the standalone defaults.
*
* Emits four files, chosen so each isolates a different reader hot path:
*
*   base_uncompressed.sav  no compression       raw row memcpy
*   base_bytecode.sav      SAV bytecode         per-cell command dispatch
*   base_zsav.zsav         ZSAV zlib blocks     inflate + dispatch
*   very_long_strings.sav  A300/A2000 columns   segment reassembly
*
* The windows-1252 counterpart of the base file is built separately by
* windows1252.sps, because SET LOCALE has to precede the data.

DEFINE !rows() 1000000 !ENDDEFINE.

INSERT FILE='base_data.sps'.

SAVE OUTFILE='data/base_bytecode.sav' /COMPRESSED.
SAVE OUTFILE='data/base_uncompressed.sav' /UNCOMPRESSED.
SAVE OUTFILE='data/base_zsav.zsav' /ZCOMPRESSED.

* ---------------------------------------------------------------------
* Very long strings. The wire level stores an A300 as two segments and
* an A2000 as eight, which the reader has to reassemble and truncate.
* Rows here are ~2.3 KB against the base file's ~200 bytes, so this gets
* its own smaller count -- what matters is per-row reassembly, not bulk.
* ---------------------------------------------------------------------

DEFINE !vlsrows() 50000 !ENDDEFINE.

INPUT PROGRAM.
STRING narrative (A300).
STRING transcript (A2000).
STRING tag (A8).
LOOP #i = 1 TO !vlsrows.
+ COMPUTE id = #i.
+ COMPUTE tag = CONCAT('t', LTRIM(STRING(MOD(#i, 900), F4.0))).
+ COMPUTE narrative = CONCAT('case ', LTRIM(STRING(#i, F8.0)),
    ' narrative text that runs on to fill the declared width').
+ COMPUTE transcript = CONCAT('transcript ', LTRIM(STRING(#i, F8.0)),
    ' body; filler to occupy a very long string column').
+ END CASE.
END LOOP.
END FILE.
END INPUT PROGRAM.

VARIABLE LABELS narrative 'Case narrative' transcript 'Interview transcript'.
ADD VALUE LABELS narrative 'case 1' 'The first case'.
MISSING VALUES narrative ('case 2').

SAVE OUTFILE='data/very_long_strings.sav' /COMPRESSED.
