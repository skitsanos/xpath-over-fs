//! Compare search strategies on the same known regular files. Check each
//! bounded result against the complete ContentQuery outside the timed region.
#[path = "../src/query/content/reader.rs"]
mod reader;

use grep_regex::RegexMatcherBuilder;
use grep_searcher::{Searcher, SearcherBuilder, Sink, SinkMatch};
use memchr::memmem::Finder;
use std::{
    fs,
    io::{self, Read},
    path::PathBuf,
    time::Instant,
};
use xpath_over_fs::{CompiledQuery, ContentQuery, QueryLimits, QueryValue, ResultNode};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const LARGE: usize = 256 * 1024;
const WARMUPS: usize = 3;
const SAMPLES: usize = 21;

#[derive(Clone, Copy, Debug)]
enum Case {
    Small,
    Filtered,
    Early,
    Boundary,
    Late,
    Miss,
    LongLine,
    Binary,
}

impl Case {
    fn small(self) -> bool {
        matches!(self, Self::Small | Self::Filtered)
    }

    fn file(self, index: usize) -> (Vec<u8>, bool) {
        let len = if self.small() { 2048 } else { LARGE };
        let mut bytes = vec![b'x'; len];
        if !matches!(self, Self::LongLine) {
            for i in (79..len).step_by(80) {
                bytes[i] = b'\n';
            }
        }
        let start = match self {
            Self::Small | Self::Filtered if index % 8 >= 4 => None,
            Self::Miss => None,
            Self::Late => Some(len - 4),
            Self::Boundary => Some(reader::BLOCK - 2),
            Self::Binary => {
                bytes[200] = 0;
                Some(4)
            }
            _ => Some(4),
        };
        if let Some(i) = start {
            bytes[i..i + 4].copy_from_slice(b"TODO");
        }
        (bytes, start.is_some() && !matches!(self, Self::Binary))
    }
}

struct FirstMatch(bool);
impl Sink for FirstMatch {
    type Error = io::Error;
    fn matched(&mut self, _: &Searcher, _: &SinkMatch<'_>) -> io::Result<bool> {
        self.0 = true;
        Ok(false)
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Counts {
    opens: usize,
    bytes: u64,
    binary: usize,
    matches: Vec<usize>,
}

fn scan(
    paths: &[PathBuf],
    size: u64,
    mut find: impl FnMut(&mut dyn Read) -> io::Result<bool>,
) -> io::Result<Counts> {
    let mut counts = Counts::default();
    for (i, path) in paths.iter().enumerate() {
        let file = fs::File::open(path)?;
        counts.opens += 1;
        let outcome = reader::search(file, size, &mut find)?;
        counts.bytes += outcome.bytes;
        counts.binary += usize::from(outcome.binary);
        if outcome.matched {
            counts.matches.push(i);
        }
    }
    Ok(counts)
}

fn paths(value: QueryValue) -> Vec<PathBuf> {
    let QueryValue::Nodes(nodes) = value else {
        panic!("expected nodes")
    };
    nodes
        .into_iter()
        .map(|node| {
            let ResultNode::Entry(entry) = node else {
                panic!("expected entry")
            };
            entry.path
        })
        .collect()
}

struct Fixture {
    temp: tempfile::TempDir,
    files: usize,
    size: u64,
    candidates: Vec<PathBuf>,
    expected: Vec<PathBuf>,
    stats: xpath_over_fs::ContentStats,
}

fn prepare(case: Case) -> Result<Fixture> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let files = if case.small() { 256 } else { 16 };
    let size = if case.small() { 2048 } else { LARGE as u64 };
    let filtered = matches!(case, Case::Filtered);
    let mut expected = Vec::new();
    for i in 0..files {
        let (data, matched) = case.file(i);
        let ext = if i % 4 == 0 { "rs" } else { "txt" };
        let path = root.join(format!("f{i:04}.{ext}"));
        fs::write(&path, data)?;
        if matched && (!filtered || ext == "rs") {
            expected.push(path);
        }
    }
    let selector = if filtered {
        "//file[@extension='rs']"
    } else {
        "//file"
    };
    let candidates = paths(CompiledQuery::compile(selector)?.evaluate(root)?);
    let query = ContentQuery::compile(&format!("{selector}[fs:contains(., 'TODO')]"))?;
    let (result, stats) = query.evaluate_with_stats(root, QueryLimits::default(), size)?;
    assert_eq!(paths(result), expected);
    assert_eq!(
        stats.content_opens,
        if filtered { files / 4 } else { files }
    );

    Ok(Fixture {
        temp,
        files,
        size,
        candidates,
        expected,
        stats,
    })
}

fn run(case: Case) -> Result<()> {
    let Fixture {
        temp,
        files,
        size,
        candidates,
        expected,
        stats,
    } = prepare(case)?;
    let finder = Finder::new("TODO");
    let matcher = RegexMatcherBuilder::new()
        .fixed_strings(true)
        .build("TODO")?;
    let mut searcher = SearcherBuilder::new()
        .line_number(false)
        .bom_sniffing(false)
        .build();
    let mut samples = [Vec::new(), Vec::new()];
    let mut counts = [None, None];
    for round in 0..WARMUPS + SAMPLES {
        for engine in [round % 2, 1 - round % 2] {
            let start = Instant::now();
            let measured = if engine == 0 {
                scan(&candidates, size, |input| reader::contains(input, &finder))?
            } else {
                scan(&candidates, size, |input| {
                    let mut sink = FirstMatch(false);
                    searcher.search_reader(&matcher, input, &mut sink)?;
                    Ok(sink.0)
                })?
            };
            let elapsed = start.elapsed().as_nanos();
            assert!(
                measured
                    .matches
                    .iter()
                    .map(|&i| &candidates[i])
                    .eq(&expected)
            );
            assert_eq!(measured.opens, stats.content_opens);
            assert_eq!(measured.binary, stats.binary_skips);
            assert!(measured.bytes <= size * measured.opens as u64);
            if engine == 0 {
                assert_eq!(measured.bytes, stats.bytes_read);
            }
            if let Some(previous) = &counts[engine] {
                assert_eq!(previous, &measured);
            }
            counts[engine] = Some(measured);
            if round >= WARMUPS {
                samples[engine].push(elapsed);
            }
        }
    }
    for (i, name) in ["bounded", "grep-searcher"].iter().enumerate() {
        let c = counts[i].as_ref().unwrap();
        samples[i].sort_unstable();
        let ms = |j: usize| samples[i][j] as f64 / 1e6;
        println!(
            "{case:?}\t{name}\t{files}\t{size}\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{:.3}",
            c.opens,
            c.bytes,
            c.binary,
            c.matches.len(),
            ms(0),
            ms(SAMPLES / 2),
            ms(SAMPLES - 1)
        );
    }
    temp.close()?;
    Ok(())
}

fn main() -> Result<()> {
    println!(
        "case\tengine\tfiles\tfile_bytes\topens\tbytes_read\tbinary_skips\tmatches\tmin_ms\tmedian_ms\tmax_ms"
    );
    for case in [
        Case::Small,
        Case::Filtered,
        Case::Early,
        Case::Boundary,
        Case::Late,
        Case::Miss,
        Case::LongLine,
        Case::Binary,
    ] {
        run(case)?;
    }
    Ok(())
}
