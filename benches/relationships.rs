//! Release benchmark. Each timed evaluation opens a fresh tree.
use std::{fs, path::Path, time::Instant};
use xpath_over_fs::{CompiledQuery, QueryLimits, QueryValue};

const PROJECT: &str = "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]";

fn measure(root: &Path, case: &str, n: usize, source: &str) {
    let query = CompiledQuery::compile(source).unwrap();
    let limits = QueryLimits::default();
    let expected = query.evaluate_reference_with_stats(root, limits).unwrap();
    let cardinality = match &expected.0 {
        QueryValue::Nodes(nodes) => nodes.len(),
        QueryValue::Number(count) => *count as usize,
        _ => unreachable!(),
    };
    assert_eq!(query.evaluate_with_stats(root, limits).unwrap(), expected);
    for mode in ["auto", "reference"] {
        let mut times = [0.0; 3];
        for time in &mut times {
            let start = Instant::now();
            let result = if mode == "auto" {
                query.evaluate_with_stats(root, limits)
            } else {
                query.evaluate_reference_with_stats(root, limits)
            }
            .unwrap();
            *time = start.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(result, expected);
        }
        times.sort_by(f64::total_cmp);
        let stats = expected.1;
        println!(
            "{case}\t{n}\t{mode}\t{:.3}\t{cardinality}\t{}\t{}\t{}",
            times[1], stats.directory_reads, stats.metadata_reads, stats.peak_retained_entries
        );
    }
}

fn projects(n: usize) {
    for case in ["missing", "early", "late", "nested"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        if case != "missing" {
            fs::write(root.join("Cargo.toml"), []).unwrap();
        }
        let sub = root.join("sub");
        if case == "nested" {
            fs::create_dir(&sub).unwrap();
            fs::write(sub.join("Cargo.toml"), []).unwrap();
        }
        let prefix = if case == "late" { "0" } else { "f" };
        for i in 0..n {
            let parent = if case == "nested" && i >= n / 2 {
                &sub
            } else {
                root
            };
            fs::write(parent.join(format!("{prefix}{i:04}.rs")), []).unwrap();
        }
        measure(root, case, n, PROJECT);
    }
}
fn siblings(n: usize) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for i in 0..n {
        fs::write(root.join(format!("f{i:04}.pdf")), []).unwrap();
    }
    for axis in ["preceding", "following"] {
        for (case, path) in [
            ("projected", format!("//file/{axis}-sibling::file/@name")),
            ("exists", format!("//file[{axis}-sibling::file]")),
            (
                "absent",
                format!("//file[{axis}-sibling::file[@name='no-match']]"),
            ),
        ] {
            measure(
                root,
                &format!("{case}-{axis}"),
                n,
                &format!("count({path})"),
            );
        }
        for filter in ["", "[1]"] {
            let case = format!("{axis}{filter}");
            let source = format!("count(//file/{axis}-sibling::file{filter})");
            measure(root, &case, n, &source);
            let filtered = format!("count(//file[@extension='pdf']/{axis}-sibling::file{filter})");
            measure(root, &format!("filtered-{case}"), n, &filtered);
            for (label, test) in [
                ("dense", "@extension='pdf'"),
                ("sparse", "@name='f0001.pdf'"),
            ] {
                let query = format!("count(//file/{axis}-sibling::file[{test}]{filter})");
                measure(root, &format!("{label}-{case}"), n, &query);
            }
        }
    }
}

fn main() {
    println!(
        "case\twidth\tmode\tmedian_ms\tresults\tdirectory_reads\tmetadata_reads\tpeak_entries"
    );
    for n in [256, 512, 1024, 2048] {
        projects(n);
        if n <= 1024 {
            siblings(n);
        }
    }
}
