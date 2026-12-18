/// Shell-like word splitter state (POSIX-ish quoting, no expansion).
#[derive(Default)]
struct WordLexer { toks: Vec<String>, cur: String, has_tok: bool, sq: bool, dq: bool, esc: bool }

impl WordLexer {
    fn feed(&mut self, ch: char) {
        if self.esc { self.cur.push(ch); self.esc = false; self.has_tok = true; }
        else if self.sq { self.feed_single_quoted(ch); }
        else if self.dq { self.feed_double_quoted(ch); }
        else { self.feed_bare(ch); }
    }

    fn feed_single_quoted(&mut self, ch: char) {
        if ch == '\'' { self.sq = false; } else { self.cur.push(ch); }
    }

    fn feed_double_quoted(&mut self, ch: char) {
        match ch {
            '"' => self.dq = false,
            '\\' => self.esc = true,
            _ => self.cur.push(ch),
        }
    }

    fn feed_bare(&mut self, ch: char) {
        match ch {
            '\\' => { self.esc = true; self.has_tok = true; }
            '\'' => { self.sq = true; self.has_tok = true; }
            '"' => { self.dq = true; self.has_tok = true; }
            c if c.is_whitespace() => self.end_word(),
            _ => { self.cur.push(ch); self.has_tok = true; }
        }
    }

    fn end_word(&mut self) {
        if self.has_tok { self.toks.push(std::mem::take(&mut self.cur)); self.has_tok = false; }
    }
}

pub fn shlex_split(s: &str) -> Option<Vec<String>> {
    let mut lx = WordLexer::default();
    s.chars().for_each(|ch| lx.feed(ch));
    if lx.sq || lx.dq || lx.esc { return None; }
    lx.end_word();
    Some(lx.toks)
}

/// Splitter state for `;` / `&&` chains of `|` pipelines.
struct ChainSplitter<'a> { cmd: &'a str, chains: Vec<Vec<String>>, cur_pipe: Vec<String>, start: usize, sq: bool, dq: bool, esc: bool }

impl<'a> ChainSplitter<'a> {
    fn new(cmd: &'a str) -> Self {
        Self { cmd, chains: Vec::new(), cur_pipe: Vec::new(), start: 0, sq: false, dq: false, esc: false }
    }

    /// Consumes the byte at `i`; returns the next index, or None when the command must be rejected.
    fn step(&mut self, i: usize) -> Option<usize> {
        let bytes = self.cmd.as_bytes();
        let (ch, next) = (bytes[i], bytes.get(i + 1).copied());
        if self.esc { self.esc = false; }
        else if ch == b'\\' && !self.sq { self.esc = true; }
        else if ch == b'\'' && !self.dq { self.sq = !self.sq; }
        else if ch == b'"' && !self.sq { self.dq = !self.dq; }
        else if !self.sq && (ch == b'`' || (ch == b'$' && next == Some(b'('))) { return None; }
        else if !self.sq && !self.dq { return self.operator(i, ch, next); }
        Some(i + 1)
    }

    fn operator(&mut self, i: usize, ch: u8, next: Option<u8>) -> Option<usize> {
        match (ch, next) {
            (b'>' | b'<' | b'\n', _) | (b'|', Some(b'|')) => None,
            (b'|', _) => { self.cut_stage(i, i + 1); Some(i + 1) }
            (b';', _) => { self.cut_stage(i, i + 1); self.end_chain(); Some(i + 1) }
            (b'&', Some(b'&')) => { self.cut_stage(i, i + 2); self.end_chain(); Some(i + 2) }
            (b'&', _) => None,
            _ => Some(i + 1),
        }
    }

    fn cut_stage(&mut self, end: usize, next_start: usize) {
        self.cur_pipe.push(self.cmd[self.start..end].trim().to_string());
        self.start = next_start;
    }

    fn end_chain(&mut self) { self.chains.push(std::mem::take(&mut self.cur_pipe)); }

    fn finish(mut self) -> Option<Vec<Vec<String>>> {
        if self.sq || self.dq || self.esc { return None; }
        self.cur_pipe.push(self.cmd[self.start..].trim().to_string());
        self.end_chain();
        let invalid_pipe = |p: &Vec<String>| p.is_empty() || p.len() > 3 || p.iter().any(String::is_empty);
        if self.chains.is_empty() || self.chains.len() > 6 || self.chains.iter().any(invalid_pipe) { return None; }
        Some(self.chains)
    }
}

pub fn split_chain_and_pipes(cmd: &str) -> Option<Vec<Vec<String>>> {
    let mut sp = ChainSplitter::new(cmd);
    let mut i = 0;
    while i < cmd.len() { i = sp.step(i)?; }
    sp.finish()
}

#[cfg(test)]
mod tests;
