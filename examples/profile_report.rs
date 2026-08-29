//! Parses a samply profile (Firefox Processed Profile JSON) and prints the
//! top N functions by inclusive time, filtered to this crate's symbols.
//!
//! Inclusive time means a function is counted for every sample where it
//! appears anywhere in the call stack -- not just at the leaf. This way
//! `read_record` gets credit for all the I/O, decompression and decoding
//! it calls into, which is what makes the number answer "where does a
//! row read go" rather than "which leaf ticked most often". Self time is
//! reported alongside it, and a function whose two numbers diverge is
//! the interesting kind: high inclusive with low self means the cost is
//! in what it calls.
//!
//! Supports samply's `--unstable-presymbolicate` sidecar (`.syms.json`)
//! for resolving addresses to function names, as well as pre-symbolicated
//! profiles (format v60+).
//!
//! Usage:
//!     `profile_report --input <profile.json|profile.json.gz> [--top <N>]`

use clap::Parser;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use zlib_rs::{Inflate, InflateFlush, Status};

#[derive(Parser)]
#[command(about = "Parse a samply profile and report top functions by inclusive/self time")]
struct Cli {
    /// Path to the samply profile (.json or .json.gz)
    #[arg(long, short)]
    input: PathBuf,

    /// Number of top functions to display
    #[arg(long, short, default_value_t = 10)]
    top: usize,

    /// Include frames from dependencies and the standard library, not
    /// just this crate's.
    ///
    /// Off by default because our own functions are what we can change.
    /// Turn it on when a frame of ours has high inclusive time and low
    /// self time -- that gap is somebody else's code, and this is how to
    /// see whose. The inflate inside `zlib-rs` and the transcoding inside
    /// `encoding_rs` are both only visible this way.
    #[arg(long)]
    all_symbols: bool,

    /// Rank by inclusive time (default) or by self time.
    ///
    /// Inclusive answers "where does a row read go"; self answers "which
    /// code is actually executing". Self is the one to use with
    /// `--all-symbols`, because the runtime entry chain -- `main`,
    /// `start`, `lang_start` -- carries ~100% inclusive and 0% self, and
    /// under inclusive ranking it crowds out everything real.
    #[arg(long, default_value = "inclusive")]
    sort: SortKey,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum SortKey {
    Inclusive,
    #[value(name = "self")]
    SelfTime,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("profile_report: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<(), Box<dyn Error>> {
    let json = read_profile(&cli.input)?;
    let profile: Value = serde_json::from_str(&json)?;
    let symbol_map = load_sidecar_symbols(&cli.input);

    print_top_functions(&profile, &symbol_map, cli.top, cli.all_symbols, cli.sort);
    Ok(())
}

// ---------------------------------------------------------------------------
// File I/O
// ---------------------------------------------------------------------------

fn read_profile(path: &Path) -> Result<String, Box<dyn Error>> {
    let mut reader = BufReader::new(open(path)?);

    let is_gzip = path.extension().is_some_and(|ext| ext == "gz") || {
        let mut magic = [0u8; 2];
        if reader.read_exact(&mut magic).is_ok() {
            reader = BufReader::new(open(path)?);
            magic == [0x1f, 0x8b]
        } else {
            false
        }
    };

    if is_gzip {
        let mut compressed = Vec::new();
        reader.read_to_end(&mut compressed)?;
        return gunzip(&compressed);
    }

    let mut json = String::new();
    reader.read_to_string(&mut json)?;
    Ok(json)
}

/// Opens a file, naming it in the error when that fails.
///
/// `io::Error` alone says "No such file or directory" without saying
/// which, and the path is the whole of what the reader needs to fix it.
fn open(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|error| format!("cannot open {}: {error}", path.display()))
}

/// Inflates a whole gzip member into a string.
///
/// `window_bits` of `16 + 15` is what selects the gzip header over
/// zlib's; the loop grows the output because a gzip member does not say
/// how big it inflates to until its trailer.
fn gunzip(compressed: &[u8]) -> Result<String, Box<dyn Error>> {
    const CHUNK: usize = 1 << 20;
    const TOO_LARGE: &str = "gzip profile inflates past what this platform can address";

    let mut inflate = Inflate::new(true, 16 + 15);
    let mut out: Vec<u8> = Vec::with_capacity(compressed.len() * 4);
    let mut consumed = 0;
    loop {
        let filled = out.len();
        out.resize(filled + CHUNK, 0);
        let before_in = inflate.total_in();
        let before_out = inflate.total_out();
        let status = inflate
            .decompress(
                &compressed[consumed..],
                &mut out[filled..],
                InflateFlush::NoFlush,
            )
            .map_err(|error| format!("gzip profile is corrupt: {}", error.as_str()))?;
        let read = inflate.total_in() - before_in;
        let written = inflate.total_out() - before_out;
        consumed += usize::try_from(read).map_err(|_| TOO_LARGE)?;
        let produced = usize::try_from(written).map_err(|_| TOO_LARGE)?;
        out.truncate(filled + produced);
        match status {
            Status::StreamEnd => break,
            // No output and no input left means the member wants bytes
            // the file does not have.
            _ if produced == 0 && consumed == compressed.len() => {
                return Err("gzip profile ends mid-stream".into());
            }
            _ => {}
        }
    }
    let json = String::from_utf8(out).map_err(|_| "profile is not valid UTF-8")?;
    Ok(json)
}

// ---------------------------------------------------------------------------
// Sidecar symbol resolution (.syms.json)
// ---------------------------------------------------------------------------

/// An address range [rva, rva + size) mapped to a function name.
struct SymbolEntry {
    rva: u64,
    size: u64,
    name: String,
}

/// Load the `.syms.json` sidecar file if it exists, building a flat list of
/// address-to-name mappings sorted by RVA for binary search.
fn load_sidecar_symbols(profile_path: &Path) -> Vec<SymbolEntry> {
    let sidecar_path = sidecar_path_for(profile_path);
    let Some(sidecar_path) = sidecar_path else {
        return Vec::new();
    };

    let Ok(file) = File::open(&sidecar_path) else {
        return Vec::new();
    };
    let Ok(syms): Result<Value, _> = serde_json::from_reader(BufReader::new(file)) else {
        return Vec::new();
    };

    let Some(string_table) = syms["string_table"].as_array() else {
        return Vec::new();
    };
    let Some(data) = syms["data"].as_array() else {
        return Vec::new();
    };

    let mut entries = Vec::new();
    for lib in data {
        let Some(symbol_table) = lib["symbol_table"].as_array() else {
            continue;
        };
        for sym in symbol_table {
            let Some(rva) = sym["rva"].as_u64() else {
                continue;
            };
            let size = sym["size"].as_u64().unwrap_or(0);
            let Some(name_idx) = sym["symbol"].as_u64() else {
                continue;
            };
            let Some(name_idx) = usize::try_from(name_idx).ok() else {
                continue;
            };
            let Some(name) = string_table.get(name_idx).and_then(|v| v.as_str()) else {
                continue;
            };
            entries.push(SymbolEntry {
                rva,
                size,
                name: name.to_owned(),
            });
        }
    }

    entries.sort_by_key(|e| e.rva);
    entries
}

/// Derive the sidecar path: `foo.json.gz` -> `foo.json.syms.json`.
fn sidecar_path_for(profile_path: &Path) -> Option<PathBuf> {
    let s = profile_path.to_str()?;
    let base = s
        .strip_suffix(".json.gz")
        .or_else(|| s.strip_suffix(".json"))?;
    let sidecar = format!("{base}.json.syms.json");
    let path = PathBuf::from(sidecar);
    if path.exists() { Some(path) } else { None }
}

/// Resolve a hex address string like `"0x4c8c2"` to a function name using
/// the sidecar symbol map. Returns `None` if the address is not in any range.
fn resolve_address<'a>(name: &str, symbol_map: &'a [SymbolEntry]) -> Option<&'a str> {
    let addr = u64::from_str_radix(name.strip_prefix("0x")?, 16).ok()?;

    // Binary search: find the last entry whose rva <= addr.
    let idx = symbol_map.partition_point(|e| e.rva <= addr);
    if idx == 0 {
        return None;
    }
    let entry = &symbol_map[idx - 1];
    if addr < entry.rva + entry.size {
        Some(&entry.name)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Profile tables and stack walking
// ---------------------------------------------------------------------------

/// Lookup tables needed to resolve a stack sample to a function name.
/// In format v49 (samply 0.13.x) these live per-thread; in format v60+
/// they are under the top-level `shared` key.
struct Tables<'a> {
    string_array: &'a [Value],
    func_name_indices: &'a [Value],
    frame_func_indices: &'a [Value],
    stack_frame_indices: &'a [Value],
    stack_prefix: &'a [Value],
}

impl<'a> Tables<'a> {
    /// Resolve a stack index to the function name at that frame.
    fn resolve_frame(&self, stack_idx: u64) -> Option<&'a str> {
        let stack_idx = usize::try_from(stack_idx).ok()?;
        let frame_idx = self.stack_frame_indices.get(stack_idx)?.as_u64()?;
        let frame_idx = usize::try_from(frame_idx).ok()?;
        let func_idx = self.frame_func_indices.get(frame_idx)?.as_u64()?;
        let func_idx = usize::try_from(func_idx).ok()?;
        let name_idx = self.func_name_indices.get(func_idx)?.as_u64()?;
        let name_idx = usize::try_from(name_idx).ok()?;
        self.string_array.get(name_idx)?.as_str()
    }

    /// Walk the full stack from leaf to root, collecting every function name.
    /// Each function is yielded at most once per sample (deduped within a
    /// single stack walk) so recursive functions are not double-counted.
    fn walk_stack(&self, leaf_stack_idx: u64) -> Vec<&'a str> {
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        let mut current = Some(leaf_stack_idx);

        while let Some(idx) = current {
            if let Some(name) = self.resolve_frame(idx)
                && seen.insert(name)
            {
                result.push(name);
            }
            current = usize::try_from(idx)
                .ok()
                .and_then(|i| self.stack_prefix.get(i))
                .and_then(Value::as_u64);
        }
        result
    }
}

// ---------------------------------------------------------------------------
// Report generation
// ---------------------------------------------------------------------------

fn print_top_functions(
    profile: &Value,
    symbol_map: &[SymbolEntry],
    top_n: usize,
    all_symbols: bool,
    sort: SortKey,
) {
    let Some(threads) = profile["threads"].as_array() else {
        println!("No threads found in profile.");
        return;
    };

    let shared_tables = try_shared_tables(profile);

    // Inclusive: counted for every sample where the function appears anywhere
    // in the stack. Self: counted only when the function is the leaf frame.
    let mut inclusive_counts: HashMap<String, u64> = HashMap::new();
    let mut self_counts: HashMap<String, u64> = HashMap::new();
    let mut total_samples: u64 = 0;

    for thread in threads {
        let Some(stacks) = thread["samples"]["stack"].as_array() else {
            continue;
        };
        let weights = thread["samples"]["weight"].as_array();

        let per_thread_tables = if shared_tables.is_none() {
            tables_from(thread)
        } else {
            None
        };
        let Some(tables) = shared_tables.as_ref().or(per_thread_tables.as_ref()) else {
            continue;
        };

        for (i, stack_val) in stacks.iter().enumerate() {
            let Some(stack_idx) = stack_val.as_u64() else {
                continue;
            };
            let weight = weights
                .and_then(|w| w.get(i))
                .and_then(Value::as_u64)
                .unwrap_or(1);

            let stack = tables.walk_stack(stack_idx);

            // The first entry from walk_stack is the leaf frame.
            if let Some(&leaf_name) = stack.first() {
                let resolved = resolve_address(leaf_name, symbol_map).unwrap_or(leaf_name);
                *self_counts.entry(resolved.to_owned()).or_default() += weight;
            }

            for raw_name in stack {
                let resolved = resolve_address(raw_name, symbol_map).unwrap_or(raw_name);
                *inclusive_counts.entry(resolved.to_owned()).or_default() += weight;
            }
            total_samples += weight;
        }
    }

    if total_samples == 0 {
        println!("No samples found in profile.");
        return;
    }

    let mut own_functions: Vec<(&str, u64)> = inclusive_counts
        .iter()
        .filter(|(name, _)| all_symbols || is_own_code(name))
        .map(|(name, count)| (name.as_str(), *count))
        .collect();
    own_functions.sort_by_key(|(name, inclusive)| {
        let key = match sort {
            SortKey::Inclusive => *inclusive,
            SortKey::SelfTime => self_counts.get(*name).copied().unwrap_or(0),
        };
        // Name breaks ties so the ordering is stable run to run rather
        // than following HashMap iteration order.
        (std::cmp::Reverse(key), *name)
    });

    let sampling_interval_ms = 1.0;
    #[allow(clippy::cast_precision_loss)]
    let display: Vec<_> = own_functions
        .iter()
        .take(top_n)
        .map(|(name, incl)| {
            let short_name = shorten(name);
            let self_count = self_counts.get(*name).copied().unwrap_or(0);
            let incl_pct = (*incl as f64 / total_samples as f64) * 100.0;
            let self_pct = (self_count as f64 / total_samples as f64) * 100.0;
            let incl_ms = *incl as f64 * sampling_interval_ms;
            (short_name, incl_pct, self_pct, incl_ms)
        })
        .collect();

    let header = "Function";
    let name_width = display
        .iter()
        .map(|(name, _, _, _)| name.len())
        .max()
        .unwrap_or(0)
        .max(header.len());
    let total_width = name_width + 27;

    println!();
    println!(
        "{:<name_width$} {:>8} {:>8} {:>8}",
        header, "Incl %", "Self %", "~Incl ms",
    );
    println!("{}", "-".repeat(total_width));

    for (short_name, incl_pct, self_pct, incl_ms) in display {
        println!("{short_name:<name_width$} {incl_pct:>7.1}% {self_pct:>7.1}% {incl_ms:>7.0} ms");
    }

    println!("{}", "-".repeat(total_width));
    println!("  ({total_samples} total samples)");
}

/// Try to build tables from the top-level `shared` key (format v60+).
fn try_shared_tables(profile: &Value) -> Option<Tables<'_>> {
    tables_from(profile.get("shared")?)
}

/// Build tables from a JSON object that contains stringArray, funcTable, etc.
/// Works for both a per-thread object (v49) and the shared object (v60+);
/// `None` when the object carries none of them, which is how a thread
/// that keeps its tables elsewhere is skipped rather than fatal.
fn tables_from(source: &Value) -> Option<Tables<'_>> {
    Some(Tables {
        string_array: source["stringArray"].as_array()?,
        func_name_indices: source["funcTable"]["name"].as_array()?,
        frame_func_indices: source["frameTable"]["func"].as_array()?,
        stack_frame_indices: source["stackTable"]["frame"].as_array()?,
        stack_prefix: source["stackTable"]["prefix"].as_array()?,
    })
}

/// Returns true if the function name looks like it belongs to this crate.
fn is_own_code(name: &str) -> bool {
    let patterns = ["spss_sav::", "profile::"];
    patterns.iter().any(|p| name.contains(p))
}

/// Shorten a fully qualified Rust symbol to something readable.
fn shorten(name: &str) -> &str {
    if let Some(rest) = name.strip_prefix("spss_sav::") {
        rest
    } else if let Some(rest) = name.strip_prefix("profile::") {
        rest
    } else {
        name
    }
}
