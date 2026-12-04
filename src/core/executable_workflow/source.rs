use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum SourceFile {
    #[serde(rename = "planning.py")]
    Planning,
    #[serde(rename = "implementation.py")]
    Implementation,
}

/// One-based line and zero-based UTF-8 byte column, matching Python AST positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceLocation {
    pub line: u32,
    pub column: u32,
}

/// Half-open span in the exact private source artifact used for compilation.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSpan {
    pub file: SourceFile,
    pub source_digest: String,
    pub start: SourceLocation,
    pub end: SourceLocation,
}

pub struct WorkflowSource<'a> {
    file: SourceFile,
    text: &'a str,
    digest: String,
    lines: Vec<usize>,
}

impl<'a> WorkflowSource<'a> {
    pub fn new(file: SourceFile, text: &'a str) -> Self {
        let mut lines = vec![0];
        // Python treats CR, LF and CRLF as line breaks.
        let mut bytes = text.bytes().enumerate().peekable();
        while let Some((index, byte)) = bytes.next() {
            match byte {
                b'\r' if bytes.next_if(|(_, next)| *next == b'\n').is_some() => {
                    lines.push(index + 2)
                }
                b'\r' | b'\n' => lines.push(index + 1),
                _ => {}
            }
        }
        Self {
            file,
            text,
            digest: format!("{:x}", Sha256::digest(text.as_bytes())),
            lines,
        }
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn excerpt(&self, span: &SourceSpan) -> Option<&'a str> {
        if span.file != self.file || span.source_digest != self.digest {
            return None;
        }
        let start = self.offset(span.start)?;
        let end = self.offset(span.end)?;
        (start < end).then(|| self.text.get(start..end)).flatten()
    }

    fn offset(&self, location: SourceLocation) -> Option<usize> {
        let line = location.line.checked_sub(1)? as usize;
        let start = *self.lines.get(line)?;
        let end = self.lines.get(line + 1).copied().unwrap_or(self.text.len());
        let content = self.text[start..end].trim_end_matches(['\r', '\n']);
        let column = location.column as usize;
        content.is_char_boundary(column).then_some(start + column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_only_matching_source_and_valid_python_byte_columns() {
        let source = WorkflowSource::new(SourceFile::Planning, "#\rα = w.activity(\r\n  id='x')\n");
        let mut span = SourceSpan {
            file: SourceFile::Planning,
            source_digest: source.digest().into(),
            start: SourceLocation { line: 2, column: 5 },
            end: SourceLocation { line: 3, column: 9 },
        };
        assert_eq!(source.excerpt(&span), Some("w.activity(\r\n  id='x')"));
        span.start.column = 1;
        assert_eq!(source.excerpt(&span), None);
        span.start.column = 50;
        assert_eq!(source.excerpt(&span), None);
        span.start.column = 5;
        span.file = SourceFile::Implementation;
        assert_eq!(source.excerpt(&span), None);
        span.file = SourceFile::Planning;
        span.source_digest.clear();
        assert_eq!(source.excerpt(&span), None);
    }
}
