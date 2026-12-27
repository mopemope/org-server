use anyhow::{Context, Result};
use std::{
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
};
use tokio::sync::{Mutex, MutexGuard};

// HTTP and MCP share this lock across the complete read/modify/rename operation.
static WRITER: Mutex<()> = Mutex::const_new(());

pub(super) struct Document {
    guard: MutexGuard<'static, ()>,
    path: PathBuf,
    raw: String,
    // Original byte offset and terminator for each terminated line.
    breaks: Vec<(usize, &'static str)>,
    pub content: String,
}

impl Document {
    pub async fn read(path: &Path) -> Result<Self> {
        let guard = WRITER.lock().await;
        let raw = tokio::fs::read_to_string(path)
            .await
            .with_context(|| format!("Cannot read {}", path.display()))?;
        let mut breaks = Vec::new();
        let mut matches = raw.match_indices(['\r', '\n']).peekable();
        while let Some((offset, ch)) = matches.next() {
            let ending = if ch == "\n" {
                "\n"
            } else if matches
                .next_if(|&(i, s)| i == offset + 1 && s == "\n")
                .is_some()
            {
                "\r\n"
            } else {
                "\r"
            };
            breaks.push((offset, ending));
        }
        let content = raw.replace("\r\n", "\n").replace('\r', "\n");
        Ok(Self {
            guard,
            path: path.to_owned(),
            raw,
            breaks,
            content,
        })
    }

    fn line_start(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        self.breaks
            .get(line - 1)
            .map_or(self.raw.len(), |(offset, ending)| offset + ending.len())
    }

    pub async fn replace_lines(
        mut self,
        range: Range<usize>,
        replacement: Option<&str>,
    ) -> Result<()> {
        self.splice_lines(range, replacement);
        self.save().await
    }

    pub async fn replace_heading_and_body(
        mut self,
        index: usize,
        headline: &str,
        body: Range<usize>,
        text: &str,
    ) -> Result<()> {
        // Work backwards so the original heading offsets remain valid. Save only once.
        let start = self.line_start(index);
        let end = self.breaks.get(index).map_or(self.raw.len(), |b| b.0);
        if !body.is_empty() || !text.is_empty() {
            self.splice_lines(body, (!text.is_empty()).then_some(text));
        }
        self.raw.replace_range(start..end, headline);
        self.save().await
    }

    fn splice_lines(&mut self, range: Range<usize>, replacement: Option<&str>) {
        let bytes = self.line_start(range.start)..self.line_start(range.end);
        let preferred_line = if range.is_empty() {
            range.start.saturating_sub(1)
        } else {
            range.start
        };
        let ending = self
            .breaks
            .get(preferred_line)
            .or(self.breaks.last())
            .map_or("\n", |b| b.1);
        let mut insert = String::new();
        if let Some(text) = replacement {
            // Insertion after an unterminated last headline still needs a separator.
            if range.is_empty()
                && bytes.start == self.raw.len()
                && !self.raw.is_empty()
                && !self.raw.ends_with(['\r', '\n'])
            {
                insert.push_str(ending);
            }
            insert.push_str(
                &text
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .replace('\n', ending),
            );
            if range.is_empty() {
                if bytes.start < self.raw.len() || self.raw.ends_with(['\r', '\n']) {
                    insert.push_str(ending);
                }
            } else if let Some((_, last)) = self.breaks.get(range.end - 1) {
                insert.push_str(last);
            }
        }
        // Across a splice, a bare CR and a new LF still denote two physical lines.
        let before = &self.raw[..bytes.start];
        let after = &self.raw[bytes.end..];
        if before.ends_with('\r') && insert.starts_with('\n') {
            insert.insert(0, '\r');
        }
        if after.starts_with('\n')
            && (insert.ends_with('\r') || (insert.is_empty() && before.ends_with('\r')))
        {
            insert.push('\r');
        }
        self.raw.replace_range(bytes, &insert);
    }

    pub async fn append_line(mut self, text: &str) -> Result<()> {
        let ending = self.breaks.last().map_or("\n", |b| b.1);
        if !self.raw.is_empty() && !self.raw.ends_with(['\r', '\n']) {
            self.raw.push_str(ending);
        }
        self.raw.push_str(text);
        self.raw.push_str(ending);
        self.save().await
    }

    async fn save(self) -> Result<()> {
        tokio::task::spawn_blocking(move || -> Result<()> {
            let _guard = self.guard;
            let permissions = self.path.metadata()?.permissions();
            let dir = self
                .path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(self.raw.as_bytes())?;
            file.as_file().set_permissions(permissions)?;
            file.persist(&self.path)
                .with_context(|| format!("Cannot replace {}", self.path.display()))?;
            Ok(())
        })
        .await?
    }
}
