//! Run with cargo bench --locked --bench traversal. No external dataset needed.

use std::{fs, path::Path, time::Instant};
use tempfile::TempDir;
use xpath_over_fs::{CompiledQuery, EvaluationStats, QueryLimits, QueryValue, ResultNode};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const FILES: usize = 4096;
const WARMUPS: usize = 3;
const SAMPLES: usize = 21;

struct Shape {
    label: &'static str,
    directories: usize,
}

impl Shape {
    fn build(&self) -> Result<TempDir> {
        let temp = tempfile::tempdir()?;
        let mut dir = temp.path().to_owned();
        for level in 0..self.directories {
            if level > 0 {
                // Sort the next directory after the files so the first match
                // is immediately available even on the deep fixture.
                dir.push("z");
                fs::create_dir(&dir)?;
            }
            for i in 0..self.files_per_dir() {
                let ext = if i % 4 == 0 { "rs" } else { "txt" };
                let bytes = if i % 8 == 0 { "x" } else { "" };
                fs::write(dir.join(format!("f{i:04}.{ext}")), bytes)?;
            }
        }
        Ok(temp)
    }

    fn files_per_dir(&self) -> usize {
        FILES / self.directories
    }
}

struct Case {
    query: CompiledQuery,
    expected: QueryValue,
    reference: EvaluationStats,
    auto: EvaluationStats,
    samples: [Vec<u128>; 2],
}

impl Case {
    fn new(
        source: &str,
        expected: QueryValue,
        reference: EvaluationStats,
        peak: usize,
    ) -> Result<Self> {
        Ok(Self {
            query: CompiledQuery::compile(source)?,
            expected,
            reference,
            auto: EvaluationStats {
                peak_retained_entries: peak,
                ..reference
            },
            samples: Default::default(),
        })
    }

    fn measure(&mut self, root: &Path, round: usize) -> Result<()> {
        // Alternate the first evaluator in each pair to share warm-cache effects.
        for index in [round % 2, 1 - round % 2] {
            let limits = QueryLimits::default();
            let start = Instant::now();
            let (value, stats) = if index == 0 {
                self.query.evaluate_reference_with_stats(root, limits)?
            } else {
                self.query.evaluate_with_stats(root, limits)?
            };
            let ns = start.elapsed().as_nanos();
            assert_eq!(value, self.expected, "{}", self.query.source());
            let expected = if index == 0 {
                self.reference
            } else {
                self.auto
            };
            assert_eq!(stats, expected, "{}", self.query.source());
            if round >= WARMUPS {
                self.samples[index].push(ns);
            }
        }
        Ok(())
    }

    fn report(self, shape: &str) {
        let engines = [("reference", self.reference), ("auto", self.auto)];
        for ((engine, stats), mut samples) in engines.into_iter().zip(self.samples) {
            samples.sort_unstable();
            let ms = |i: usize| samples[i] as f64 / 1e6;
            println!(
                "{shape}\t{}\t{engine}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{:.3}",
                self.query.source(),
                stats.directory_reads,
                stats.metadata_reads,
                stats.peak_retained_entries,
                ms(0),
                ms(SAMPLES / 2),
                ms(SAMPLES - 1)
            );
        }
    }
}

fn cases(shape: &Shape, root: &Path) -> Result<Vec<Case>> {
    let full = EvaluationStats {
        directory_reads: shape.directories,
        metadata_reads: 0,
        peak_retained_entries: FILES + shape.directories,
    };
    let next = usize::from(shape.directories > 1);
    let shallow = EvaluationStats {
        directory_reads: 1,
        metadata_reads: 0,
        peak_retained_entries: 1 + shape.files_per_dir() + next,
    };
    let mut first_files = Vec::new();
    let mut last_sources = Vec::new();
    let last = shape.files_per_dir() - 4;
    let mut dir = root.to_owned();
    for depth in 1..=shape.directories {
        last_sources.push(ResultNode::Entry(xpath_over_fs::ResultEntry {
            path: dir.join(format!("f{last:04}.rs")),
            kind: xpath_over_fs::NodeKind::File,
            depth,
        }));
        first_files.push(ResultNode::Entry(xpath_over_fs::ResultEntry {
            path: dir.join("f0000.rs"),
            kind: xpath_over_fs::NodeKind::File,
            depth,
        }));
        dir.push("z");
    }
    Ok(vec![
        Case::new(
            "count(//file[@extension='rs' or @extension='RS'])",
            QueryValue::Number(1024.0),
            full,
            1 + next,
        )?,
        Case::new(
            "//file[@extension='rs'][last()]",
            QueryValue::Nodes(last_sources),
            full,
            2 + next,
        )?,
        Case::new(
            "//file[@extension='rs'][1]",
            QueryValue::Nodes(first_files.clone()),
            full,
            2 + next,
        )?,
        Case::new(
            "count(/directory/file)",
            QueryValue::Number(shape.files_per_dir() as f64),
            shallow,
            1,
        )?,
        Case::new(
            "count(//file[@extension='rs'])",
            QueryValue::Number(1024.0),
            full,
            1 + next,
        )?,
        Case::new(
            "count(//file[@extension='rs'][@size > 0])",
            QueryValue::Number(512.0),
            EvaluationStats {
                metadata_reads: FILES / 4,
                ..full
            },
            FILES / 4 + 1,
        )?,
        Case::new(
            "sum(//file[@extension='rs' or @extension='RS']/@size)",
            QueryValue::Number(512.0),
            EvaluationStats {
                metadata_reads: FILES / 4,
                ..full
            },
            FILES / 4 + 1,
        )?,
        Case::new(
            "sum(//file/@size)",
            QueryValue::Number(512.0),
            EvaluationStats {
                metadata_reads: FILES,
                ..full
            },
            FILES + 1,
        )?,
        Case::new(
            "(//file)[1]",
            QueryValue::Nodes(vec![first_files[0].clone()]),
            full,
            2 + next,
        )?,
        Case::new("//file[1]", QueryValue::Nodes(first_files), full, 2 + next)?,
        Case::new(
            "boolean(//file)",
            QueryValue::Boolean(true),
            shallow,
            2 + next,
        )?,
    ])
}

fn benchmark(shape: Shape) -> Result<()> {
    let temp = shape.build()?;
    let mut cases = cases(&shape, temp.path())?;
    for round in 0..WARMUPS + SAMPLES {
        for case in &mut cases {
            case.measure(temp.path(), round)?;
        }
        cases.rotate_left(1);
    }
    let rotation = (WARMUPS + SAMPLES) % cases.len();
    cases.rotate_right(rotation);
    for case in cases {
        case.report(shape.label);
    }
    temp.close()?;
    Ok(())
}

fn main() -> Result<()> {
    println!(
        "shape\tquery\tengine\tdir_reads\tmetadata_reads\tpeak_entries\tmin_ms\tmedian_ms\tmax_ms"
    );
    benchmark(Shape {
        label: "wide",
        directories: 1,
    })?;
    benchmark(Shape {
        label: "deep",
        directories: 128,
    })
}
