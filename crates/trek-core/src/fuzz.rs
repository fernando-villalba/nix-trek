//! For tests: random input for the parsers of what nix-trek doesn't
//! control (Nix's output, files on disk, a database), with no fuzzing
//! crate. Each parser's own tests make thousands of inputs from a fixed
//! seed, so a failure is the same every run, and keep the ones that failed
//! as cases of their own.

/// xorshift64: small, fast and the same everywhere.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }

    pub fn u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// From 0 to `n` - 1.
    pub fn below(&mut self, n: usize) -> usize {
        (self.u64() % n.max(1) as u64) as usize
    }

    /// True one time in `n`.
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }

    /// A number the way a parser meets them: small, on an edge, or anything.
    pub fn number(&mut self) -> String {
        match self.below(6) {
            0 => self.below(10).to_string(),
            1 => self.u64().to_string(),
            2 => format!("-{}", self.u64()),
            3 => self
                .pick(&[
                    "0",
                    "-0",
                    "4294967295",
                    "4294967296",
                    "18446744073709551615",
                    "18446744073709551616",
                    "9223372036854775807",
                    "-9223372036854775808",
                    "99999999999999999999999999",
                    "1e400",
                    "1.5",
                    "",
                    "00012",
                ])
                .to_string(),
            _ => self.below(100_000).to_string(),
        }
    }

    /// Text made of `pieces` (the words of the format at hand) and the
    /// characters that break things.
    pub fn text(&mut self, pieces: &[&str], len: usize) -> String {
        let mut s = String::new();
        for _ in 0..self.below(len + 1) {
            match self.below(10) {
                0..=4 if !pieces.is_empty() => s.push_str(self.pick(pieces)),
                5 => s.push(*self.pick(NASTY)),
                6 => s.push_str(&self.number()),
                7 => s.push(char::from(b' ' + self.below(95) as u8)),
                8 => s.push_str(self.pick(WORDS)),
                _ => s.push(*self.pick(&['-', '.', '/', ' ', '"', '\\', '\n', '\t', ':'])),
            }
        }
        s
    }

    /// `good`, damaged: bytes cut, repeated, swapped, or nasty ones put in.
    pub fn mutate(&mut self, good: &str, pieces: &[&str]) -> String {
        let mut s: Vec<char> = good.chars().collect();
        for _ in 0..1 + self.below(4) {
            let at = self.below(s.len() + 1);
            match self.below(6) {
                0 if !s.is_empty() => {
                    let to = (at + self.below(8)).min(s.len());
                    s.drain(at.min(to)..to);
                }
                1 => s
                    .splice(at..at, self.text(pieces, 3).chars())
                    .for_each(drop),
                2 if at < s.len() => s[at] = *self.pick(NASTY),
                3 => {
                    let to = (at + self.below(20)).min(s.len());
                    let copy: Vec<char> = s[at.min(to)..to].to_vec();
                    s.splice(at..at, copy).for_each(drop);
                }
                4 => s.truncate(at),
                _ => s.insert(at, *self.pick(NASTY)),
            }
        }
        s.into_iter().collect()
    }
}

/// Characters that have broken parsers and terminals: escapes, line ends,
/// a NUL, the marks that turn text around, ones that aren't one byte.
pub const NASTY: &[char] = &[
    '\u{1b}', '\u{7}', '\u{0}', '\r', '\n', '\t', '\u{7f}', '\u{9b}', '\u{85}', '\u{202e}',
    '\u{2066}', '\u{2028}', '\u{200b}', '\u{feff}', 'é', 'ß', '世', '😀', '\u{301}', '"', '\\',
    '\'', '$', '{', '}', '[', ']', '#', '%', '?', '&', '=', ';', ',',
];

/// Words store paths and configs have.
pub const WORDS: &[&str] = &[
    "nix",
    "hello",
    "2.12",
    "-man",
    "-dev",
    "-lib",
    "-terminfo",
    "pre1",
    "rc",
    "unstable",
    "nixos",
    "system",
    "profile",
    "-link",
    "home-manager",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "/nix/store/",
    "/nix/var/nix/profiles/",
    "{censored}",
    "/proc/",
    "result",
];

/// Whether `s` would reach a terminal as text and nothing else: no control
/// characters but line ends and tabs, and none of the marks that turn text
/// around.
pub fn safe_to_print(s: &str) -> bool {
    !s.chars().any(|c| {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

/// Runs `f` and fails if it takes longer than `secs`: for input long enough
/// that work growing with its square would never end.
pub fn within<T>(secs: u64, what: &str, f: impl FnOnce() -> T) -> T {
    let start = std::time::Instant::now();
    let out = f();
    let took = start.elapsed();
    assert!(
        took < std::time::Duration::from_secs(secs),
        "{what} took {took:?}"
    );
    out
}
