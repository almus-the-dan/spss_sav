* windows-1252 counterpart of the base profiling dataset.
*
* Regenerate with:  pspp windows1252.sps    (run from this directory)
* profile.sh rewrites the !rows count below before running.
*
* Exactly the dataset rows.sps builds, in a single-byte encoding. A
* UTF-8 file lets the reader borrow string cells straight out of the row
* buffer, since they are already valid in the declared encoding; this one
* has to transcode every one. Profiling both is how that cost is priced.
*
* SET LOCALE has to come before the data is built -- setting it just
* before SAVE leaves the file in UTF-8 -- which is the whole reason this
* is a separate script rather than one more SAVE in rows.sps.

SET LOCALE='windows-1252'.

DEFINE !rows() 1000000 !ENDDEFINE.

INSERT FILE='base_data.sps'.

SAVE OUTFILE='data/windows1252.sav' /COMPRESSED.
