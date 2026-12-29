//! Shared byte policy for the opt-in evaluator and the reader comparison.
use memchr::memmem::Finder;
use std::io::{self, Read};

pub const BLOCK: usize = 8192;

#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub matched: bool,
    pub binary: bool,
    pub bytes: u64,
}

/// Both matchers see the same probed prefix and a hard EOF at the approved size.
pub fn search(
    input: impl Read,
    size: u64,
    matcher: impl FnOnce(&mut dyn Read) -> io::Result<bool>,
) -> io::Result<Outcome> {
    let mut limited = input.take(size);
    let mut head = [0; BLOCK];
    let prefix = &mut head[..size.min(BLOCK as u64) as usize];
    limited.read_exact(prefix)?;
    let binary = prefix.contains(&0);
    let matched = !binary && matcher(&mut (&*prefix).chain(&mut limited))?;
    if !binary && !matched && limited.limit() != 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Outcome {
        matched,
        binary,
        bytes: size - limited.limit(),
    })
}

/// A needle of at most BLOCK bytes can span two adjacent reads.
/// Carry the suffix forward, including after a short read.
pub fn contains(input: &mut dyn Read, finder: &Finder<'_>) -> io::Result<bool> {
    let overlap = finder.needle().len() - 1;
    let mut buf = [0; BLOCK * 2];
    let mut kept = 0;
    loop {
        let n = match input.read(&mut buf[kept..kept + BLOCK]) {
            Ok(0) => return Ok(false),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let end = kept + n;
        if finder.find(&buf[..end]).is_some() {
            return Ok(true);
        }
        kept = end.min(overlap);
        buf.copy_within(end - kept..end, 0);
    }
}
