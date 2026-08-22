//! Command units read straight from the file.

use std::io::Read;

use crate::spss::sav::compression::data_unit_source::DataUnitSource;
use crate::spss::sav::reader_state::ReaderState;
use crate::spss::sav::sav_error::{Result, Section};
use crate::spss::sav::segment_layout::DATA_UNIT_LEN;

/// Feeds the bytecode decoder straight from the file.
///
/// The `$FL2` bytecode case, where the data section *is* the command
/// stream and there is no container to unwrap. Stateless: the reader's
/// own position is all the state there is.
#[derive(Debug, Default)]
pub(crate) struct FileUnits;

impl<R: Read> DataUnitSource<R> for FileUnits {
    /// Reads straight into the caller's buffer, one call per run.
    ///
    /// This is the whole of the `$FL2` case: the data section *is* the
    /// command stream, so a run of units is one contiguous read. The
    /// short-fill count goes back untouched for the decoder to interpret
    /// — a file that stops *within* a unit is truncated rather than
    /// finished, and only the decoder can tell those apart.
    fn next_units(&mut self, state: &mut ReaderState<R>, out: &mut [u8]) -> Result<usize> {
        debug_assert_eq!(
            out.len() % DATA_UNIT_LEN,
            0,
            "the command stream is a whole number of units",
        );
        state.read_available(out, Section::Records)
    }
}
