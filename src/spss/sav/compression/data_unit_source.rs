//! Where the bytecode decoder's command units come from.

use crate::spss::sav::reader_state::ReaderState;
use crate::spss::sav::sav_error::Result;

/// A source of 8-byte units for
/// [`BytecodeDecoder`](crate::spss::sav::compression::bytecode_decoder::BytecodeDecoder).
///
/// Exists so the decoder is written once. A `$FL2` compressed file
/// feeds it straight from the reader
/// ([`FileUnits`](crate::spss::sav::compression::file_units::FileUnits));
/// a ZSAV file feeds it from inflated blocks
/// ([`ZlibBlocks`](crate::spss::sav::compression::zlib_blocks::ZlibBlocks)).
/// Both are driven by the same [`ReaderState`], which is why that is
/// threaded through each call rather than captured by the source.
pub(crate) trait DataUnitSource<R> {
    /// Fills as much of `out` as the stream still holds, reporting how
    /// many bytes arrived.
    ///
    /// `out` is always a whole number of
    /// [`DATA_UNIT_LEN`](crate::spss::sav::segment_layout::DATA_UNIT_LEN)
    /// units, and
    /// callers read several at once: a command group names up to eight
    /// verbatim payloads, and the format lays those out contiguously
    /// after the group, so a run of them is one call rather than one
    /// call each.
    ///
    /// A short fill is deliberately **not** an error here. Returning `0`
    /// is the ordinary way a data section ends — PSPP writes no
    /// [`COMMAND_END_OF_DATA`](crate::spss::sav::record_format::COMMAND_END_OF_DATA)
    /// marker, so running out of stream is the only termination signal
    /// most real files give — while a fill that stops partway means a
    /// truncated file. Only the decoder knows which of those it is
    /// looking at, so it gets the count and draws the line itself.
    fn next_units(&mut self, state: &mut ReaderState<R>, out: &mut [u8]) -> Result<usize>;
}
