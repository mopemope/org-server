use super::{OrgMcpServer, SearchMatch};
use std::{collections::HashSet, io};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tracing::{debug, warn};
use walkdir::WalkDir;

impl OrgMcpServer {
    pub(super) async fn collect_search_matches(
        &self,
        query: &str,
        case_sensitive: bool,
        limit: usize,
    ) -> anyhow::Result<Vec<SearchMatch>> {
        let limit = limit.clamp(1, 100);
        let needle = if case_sensitive {
            query.to_owned()
        } else {
            query.to_lowercase()
        };
        let mut matches = Vec::new();
        let mut seen = HashSet::new();
        for base in &self.org_paths {
            for entry in WalkDir::new(base)
                .follow_root_links(false)
                .into_iter()
                .filter_map(Result::ok)
            {
                if !entry.file_type().is_file()
                    || entry.path().extension().is_none_or(|ext| ext != "org")
                {
                    continue;
                }
                let path = entry.into_path();
                // Configured roots are canonical and may overlap.
                if !seen.insert(path.clone()) {
                    continue;
                }
                let file = match tokio::fs::File::open(&path).await {
                    Ok(file) => file,
                    Err(e) => {
                        warn!(?path, %e, "Cannot open Org file for search");
                        continue;
                    }
                };
                let relative = self.resolve_relative_path(&path);
                let mut reader = BufReader::new(file);
                let mut bytes = Vec::new();
                let mut skip_lf = false;
                let before = matches.len();
                for line in 1.. {
                    let text = match read_line(&mut reader, &mut bytes, &mut skip_lf).await {
                        Ok(Some(text)) => text,
                        Ok(None) => break,
                        Err(e) => {
                            warn!(?path, %e, "Cannot read Org file for search");
                            matches.truncate(before);
                            break;
                        }
                    };
                    let found = if case_sensitive {
                        text.contains(&needle)
                    } else {
                        text.to_lowercase().contains(&needle)
                    };
                    if found {
                        matches.push(SearchMatch {
                            file: relative.clone(),
                            line,
                            snippet: text.trim().to_owned(),
                        });
                        if matches.len() == limit {
                            // A later encoding error invalidates all hits from this file.
                            if let Err(e) = validate_tail(&mut reader).await {
                                warn!(?path, %e, "Cannot read Org file for search");
                                matches.truncate(before);
                                break;
                            }
                            return Ok(matches);
                        }
                    }
                }
            }
        }
        debug!(%query, results = matches.len(), "search completed");
        Ok(matches)
    }
}

// No more snippets are needed. Keep at most one unfinished UTF-8 character
// between chunks, even if the rest of the file contains no newlines.
async fn validate_tail(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<()> {
    let mut buf = [0u8; 8192];
    let mut pending = 0;
    loop {
        let n = reader.read(&mut buf[pending..]).await?;
        let end = pending + n;
        match std::str::from_utf8(&buf[..end]) {
            Ok(_) if n == 0 => return Ok(()),
            Ok(_) => pending = 0,
            Err(e) if n != 0 && e.error_len().is_none() => {
                buf.copy_within(e.valid_up_to()..end, 0);
                pending = end - e.valid_up_to();
            }
            Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, e)),
        }
    }
}

// Match the parser and editor's physical lines, including CRLF split across buffers.
// Decode only a complete line so a buffer boundary may fall inside UTF-8.
async fn read_line<'a>(
    reader: &mut (impl AsyncBufRead + Unpin),
    bytes: &'a mut Vec<u8>,
    skip_lf: &mut bool,
) -> io::Result<Option<&'a str>> {
    bytes.clear();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }
        if std::mem::take(skip_lf) && chunk[0] == b'\n' {
            reader.consume(1);
            continue;
        }
        if let Some(end) = chunk.iter().position(|byte| matches!(byte, b'\r' | b'\n')) {
            bytes.extend_from_slice(&chunk[..end]);
            *skip_lf = chunk[end] == b'\r';
            reader.consume(end + 1);
            break;
        }
        let len = chunk.len();
        bytes.extend_from_slice(chunk);
        reader.consume(len);
    }
    std::str::from_utf8(bytes)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tail_validation_handles_split_and_incomplete_utf8() -> io::Result<()> {
        let mut input = vec![b'a'; 8191];
        input.extend_from_slice("日本語".as_bytes());
        validate_tail(&mut input.as_slice()).await?;
        input.pop();
        assert_eq!(
            validate_tail(&mut input.as_slice())
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        Ok(())
    }

    #[tokio::test]
    async fn split_crlf_and_utf8_across_buffers() -> io::Result<()> {
        let mut reader = BufReader::with_capacity(1, "日\r\n\r\r本\n末".as_bytes());
        let mut bytes = vec![];
        let mut skip_lf = false;
        for expected in [Some("日"), Some(""), Some(""), Some("本"), Some("末"), None] {
            assert_eq!(
                read_line(&mut reader, &mut bytes, &mut skip_lf).await?,
                expected
            );
        }
        Ok(())
    }
}
