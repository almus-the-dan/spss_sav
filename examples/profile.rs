//! Reads a generated SAV file end to end and reports throughput, one
//! phase at a time, so a sampling profiler can be pointed at a single
//! hot path rather than an average of several.
//!
//! The phases are chosen because their hot paths barely overlap:
//!
//! | Phase | What dominates |
//! |---|---|
//! | `uncompressed` | row memcpy and cell decode, no command stream |
//! | `bytecode` | per-cell command-byte dispatch |
//! | `zsav` | zlib inflate feeding that same dispatch |
//! | `dictionary` | retaining every dictionary record, not just rows |
//! | `very-long-strings` | multi-segment reassembly and truncation |
//! | `windows-1252` | transcoding string cells instead of borrowing |
//! | `wide-ascii` | schema build over thousands of variables |
//! | `wide-unicode` | the same, with non-ASCII identifiers to fold |
//!
//! Data files come from `profile/rows.sps`, `profile/windows1252.sps`
//! and `profile/wide.sps`; `profile.sh` generates them if absent. This
//! binary never writes a file — there is no writer yet, which is exactly
//! why the generators are PSPP syntax.
//!
//! Run one phase under a profiler:
//!
//! ```text
//! cargo build --example profile --profile profiling --all-features
//! samply record ./target/profiling/examples/profile --phase bytecode
//! ```
//!
//! Or every phase for a throughput table, no profiler involved:
//!
//! ```text
//! cargo run --example profile --release -- --phase all
//! ```

use std::borrow::Cow;
use std::error::Error;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::{Parser, ValueEnum};
use spss_sav::spss::sav::sav_reader_builder::SavReaderBuilder;
use spss_sav::spss::sav::string_value::StringValue;
use spss_sav::spss::sav::value::Value;

#[derive(Parser)]
#[command(about = "Profile spss_sav reader throughput, one hot path per phase")]
struct Cli {
    /// Which phase to run
    #[arg(long, short, default_value = "bytecode")]
    phase: Phase,

    /// Directory holding the generated data files
    #[arg(long, short, default_value = "profile/data")]
    data_dir: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Phase {
    Uncompressed,
    Bytecode,
    Zsav,
    Dictionary,
    VeryLongStrings,
    // Without this, clap derives `windows1252` -- its kebab-case
    // conversion sees no case boundary before a digit -- which does not
    // match the label used everywhere else, including profile.sh's
    // phase list.
    #[value(name = "windows-1252")]
    Windows1252,
    WideAscii,
    WideUnicode,
    All,
}

impl Phase {
    /// Every phase `All` expands to, in reporting order.
    const EVERY: [Phase; 8] = [
        Phase::Uncompressed,
        Phase::Bytecode,
        Phase::Zsav,
        Phase::Dictionary,
        Phase::VeryLongStrings,
        Phase::Windows1252,
        Phase::WideAscii,
        Phase::WideUnicode,
    ];

    fn label(self) -> &'static str {
        match self {
            Phase::Uncompressed => "uncompressed",
            Phase::Bytecode => "bytecode",
            Phase::Zsav => "zsav",
            Phase::Dictionary => "dictionary",
            Phase::VeryLongStrings => "very-long-str",
            Phase::Windows1252 => "windows-1252",
            Phase::WideAscii => "wide-ascii",
            Phase::WideUnicode => "wide-unicode",
            Phase::All => "all",
        }
    }

    /// The generated file this phase reads.
    fn file_name(self) -> &'static str {
        match self {
            Phase::Uncompressed => "base_uncompressed.sav",
            Phase::Zsav => "base_zsav.zsav",
            // Reads the same file as `Bytecode`, and differs only in
            // retaining the dictionary — which is the comparison.
            Phase::Bytecode | Phase::Dictionary => "base_bytecode.sav",
            Phase::VeryLongStrings => "very_long_strings.sav",
            Phase::Windows1252 => "windows1252.sav",
            Phase::WideAscii => "wide_ascii.sav",
            Phase::WideUnicode => "wide_unicode.sav",
            Phase::All => unreachable!("All is expanded before a file is needed"),
        }
    }

    /// Whether the dictionary is walked and retained, or skipped.
    fn retains_dictionary(self) -> bool {
        self == Phase::Dictionary
    }
}

/// What one phase measured.
struct Measurement {
    rows: u64,
    variables: usize,
    dictionary_records: u64,
    file_size: u64,
    elapsed: Duration,
}

/// Reads every row for its values alone, discarding dictionary payloads
/// as they are scanned.
fn read_values(path: &Path) -> Result<Measurement, Box<dyn Error>> {
    let file_size = std::fs::metadata(path)?.len();

    let start = Instant::now();
    let mut reader = SavReaderBuilder::new()
        .from_path(path)?
        .into_record_reader()?;
    let variables = reader.schema().variable_count();
    let rows = consume_rows(&mut reader)?;
    let elapsed = start.elapsed();

    Ok(Measurement {
        rows,
        variables,
        dictionary_records: 0,
        file_size,
        elapsed,
    })
}

/// Walks and retains every dictionary record, then reads every row.
///
/// The difference against [`read_values`] on the same file is what
/// retaining the dictionary costs.
fn read_dictionary_and_values(path: &Path) -> Result<Measurement, Box<dyn Error>> {
    let file_size = std::fs::metadata(path)?.len();

    let start = Instant::now();
    let mut dictionary = SavReaderBuilder::new()
        .from_path(path)?
        .into_dictionary_reader()?;

    let mut dictionary_records: u64 = 0;
    while let Some(record) = dictionary.read_record()? {
        black_box(&record);
        dictionary_records += 1;
    }

    let mut reader = dictionary.into_record_reader()?;
    let variables = reader.schema().variable_count();
    let rows = consume_rows(&mut reader)?;
    let elapsed = start.elapsed();

    Ok(Measurement {
        rows,
        variables,
        dictionary_records,
        file_size,
        elapsed,
    })
}

/// Reads and decodes every cell of every row.
///
/// Every cell is converted and handed to [`black_box`], which stands in
/// for whatever a real consumer would do with it. Without that the
/// decode is dead code and the compiler is entitled to delete the thing
/// being measured.
fn consume_rows<R: std::io::Read>(
    reader: &mut spss_sav::spss::sav::record_reader::RecordReader<R>,
) -> Result<u64, Box<dyn Error>> {
    let mut rows: u64 = 0;
    while let Some(record) = reader.read_record()? {
        for cell in record.values() {
            match cell {
                Value::Numeric(number) => {
                    black_box(number.present().unwrap_or(f64::NAN));
                }
                Value::String(text) => {
                    black_box(text.present().map_or(Cow::Borrowed(""), StringValue::text));
                }
            }
        }
        rows += 1;
    }
    Ok(rows)
}

fn run(phase: Phase, data_dir: &Path) -> Result<Measurement, Box<dyn Error>> {
    let path = data_dir.join(phase.file_name());
    if !path.exists() {
        return Err(format!(
            "{} not found -- generate the data files first with ./profile.sh",
            path.display()
        )
        .into());
    }
    if phase.retains_dictionary() {
        read_dictionary_and_values(&path)
    } else {
        read_values(&path)
    }
}

#[allow(clippy::cast_precision_loss)]
fn print_row(phase: Phase, measurement: &Measurement) {
    let size_mb = measurement.file_size as f64 / (1024.0 * 1024.0);
    let secs = measurement.elapsed.as_secs_f64();
    let rows_per_sec = measurement.rows as f64 / secs;
    let mb_per_sec = size_mb / secs;
    println!(
        "{:<14} {:>10} {:>6} {:>7} {:>9.1} {:>9.3} {:>12.0} {:>9.1}",
        phase.label(),
        measurement.rows,
        measurement.variables,
        measurement.dictionary_records,
        size_mb,
        secs,
        rows_per_sec,
        mb_per_sec,
    );
}

fn print_header() {
    println!(
        "{:<14} {:>10} {:>6} {:>7} {:>9} {:>9} {:>12} {:>9}",
        "Phase", "Rows", "Vars", "DictRec", "Size (MB)", "Time (s)", "Rows/s", "MB/s"
    );
    println!("{}", "-".repeat(84));
}

fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();

    print_header();
    if cli.phase == Phase::All {
        for phase in Phase::EVERY {
            match run(phase, &cli.data_dir) {
                Ok(measurement) => print_row(phase, &measurement),
                // One missing file should not abandon the other seven.
                Err(error) => println!("{:<14} skipped: {error}", phase.label()),
            }
        }
    } else {
        let measurement = run(cli.phase, &cli.data_dir)?;
        print_row(cli.phase, &measurement);
    }
    Ok(())
}
