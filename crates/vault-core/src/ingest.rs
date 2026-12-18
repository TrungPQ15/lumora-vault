//! Reading files into text and splitting text into chunks.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use text_splitter::{ChunkConfig, MarkdownSplitter, TextSplitter};

use crate::error::{Result, VaultError};

/// Largest file the vault reads, in bytes.
pub const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
/// Target chunk size in characters.
const CHUNK_CHARS: std::ops::Range<usize> = 600..1200;
/// Characters repeated between neighbouring chunks.
const CHUNK_OVERLAP: usize = 150;

/// Folders that never hold user documents.
const SKIPPED_DIRS: [&str; 8] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "__pycache__",
    ".idea",
];

/// How a file's text is extracted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Markdown,
    PlainText,
    Pdf,
}

/// The kind of a supported file, or `None` when the vault does not read it.
pub fn file_kind(path: &Path) -> Option<FileKind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "md" | "markdown" | "mdx" => Some(FileKind::Markdown),
        "pdf" => Some(FileKind::Pdf),
        "txt" | "text" | "rst" | "adoc" | "csv" | "tsv" | "json" | "yaml" | "yml" | "toml"
        | "xml" | "html" | "htm" | "sql" | "log" | "ini" | "rs" | "py" | "ts" | "tsx" | "js"
        | "jsx" | "cs" | "java" | "kt" | "swift" | "go" | "rb" | "php" | "c" | "h" | "cpp"
        | "hpp" | "sh" | "ps1" | "css" | "scss" | "vue" | "svelte" | "dart" => {
            Some(FileKind::PlainText)
        }
        _ => None,
    }
}

/// Supported files under `root`, sorted, skipping hidden and build folders.
pub fn discover(root: &Path) -> Result<Vec<PathBuf>> {
    if root.is_file() {
        return Ok(file_kind(root)
            .map(|_| vec![root.to_path_buf()])
            .unwrap_or_default());
    }
    if !root.is_dir() {
        return Err(VaultError::InvalidInput(format!(
            "{} is not a folder or file on this computer",
            root.display()
        )));
    }
    let mut files = Vec::new();
    let walker = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            entry.depth() == 0 || !(name.starts_with('.') || SKIPPED_DIRS.contains(&name.as_ref()))
        });
    for entry in walker.flatten() {
        if entry.file_type().is_file() && file_kind(entry.path()).is_some() {
            files.push(entry.path().to_path_buf());
        }
    }
    files.sort();
    Ok(files)
}

/// The raw bytes and text of a file.
#[derive(Debug, Clone)]
pub struct LoadedFile {
    pub kind: FileKind,
    pub bytes: u64,
    pub sha256: String,
    pub text: String,
}

/// Read a supported file into text.
pub fn load(path: &Path) -> Result<LoadedFile> {
    let document_error = |message: String| VaultError::Document {
        path: path.display().to_string(),
        message,
    };
    let kind = file_kind(path).ok_or_else(|| document_error("unsupported file type".into()))?;
    let metadata = std::fs::metadata(path).map_err(|e| document_error(e.to_string()))?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err(document_error(format!(
            "the file is larger than {} MB",
            MAX_FILE_BYTES / 1024 / 1024
        )));
    }
    let raw = std::fs::read(path).map_err(|e| document_error(e.to_string()))?;
    let sha256 = Sha256::digest(&raw)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let text = match kind {
        FileKind::Markdown | FileKind::PlainText => String::from_utf8_lossy(&raw).into_owned(),
        FileKind::Pdf => extract_pdf(&raw).map_err(document_error)?,
    };
    let text = normalise(&text);
    if text.trim().is_empty() {
        return Err(document_error("the file has no readable text".into()));
    }
    Ok(LoadedFile {
        kind,
        bytes: metadata.len(),
        sha256,
        text,
    })
}

/// PDF text extraction; the parser can panic on malformed files, so contain it.
fn extract_pdf(raw: &[u8]) -> std::result::Result<String, String> {
    let raw = raw.to_vec();
    std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&raw))
        .map_err(|_| "the PDF could not be parsed".to_owned())?
        .map_err(|e| format!("the PDF could not be read: {e}"))
}

/// Normalise line endings and drop NUL characters.
fn normalise(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\0', "")
}

/// Split text into overlapping chunks sized for embedding models.
pub fn chunk(text: &str, kind: FileKind) -> Vec<String> {
    let config = ChunkConfig::new(CHUNK_CHARS)
        .with_overlap(CHUNK_OVERLAP)
        .expect("overlap is smaller than the chunk size");
    let chunks: Vec<&str> = match kind {
        FileKind::Markdown => MarkdownSplitter::new(config).chunks(text).collect(),
        FileKind::PlainText | FileKind::Pdf => TextSplitter::new(config).chunks(text).collect(),
    };
    chunks
        .into_iter()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A human-friendly title: the first Markdown heading, else the file name.
pub fn title_for(path: &Path, text: &str, kind: FileKind) -> String {
    if kind == FileKind::Markdown
        && let Some(heading) = text
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with("# "))
            .map(|l| l.trim_start_matches("# ").trim())
        && !heading.is_empty()
    {
        return heading.to_owned();
    }
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_supported_files() {
        assert_eq!(file_kind(Path::new("a/Notes.MD")), Some(FileKind::Markdown));
        assert_eq!(file_kind(Path::new("spec.pdf")), Some(FileKind::Pdf));
        assert_eq!(file_kind(Path::new("main.rs")), Some(FileKind::PlainText));
        assert_eq!(file_kind(Path::new("photo.png")), None);
        assert_eq!(file_kind(Path::new("Makefile")), None);
    }

    #[test]
    fn discovers_files_and_skips_hidden_and_build_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("docs/guide.md"), "# Guide").unwrap();
        std::fs::write(root.join("readme.txt"), "hello").unwrap();
        std::fs::write(root.join("image.png"), [0_u8, 1]).unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "x").unwrap();
        std::fs::write(root.join(".git/config"), "x").unwrap();

        let files = discover(root).unwrap();
        let names: Vec<_> = files
            .iter()
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(names, vec!["docs/guide.md", "readme.txt"]);
    }

    #[test]
    fn rejects_a_missing_folder() {
        let error = discover(Path::new("/definitely/not/here")).unwrap_err();
        assert_eq!(error.code(), "invalid_input");
    }

    #[test]
    fn loads_text_and_hashes_content() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        std::fs::write(&file, "# Title\r\nBody").unwrap();
        let loaded = load(&file).unwrap();
        assert_eq!(loaded.text, "# Title\nBody");
        assert_eq!(loaded.sha256.len(), 64);
        assert_eq!(title_for(&file, &loaded.text, loaded.kind), "Title");
    }

    #[test]
    fn rejects_empty_and_unreadable_files() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty.txt");
        std::fs::write(&empty, "   \n").unwrap();
        assert_eq!(load(&empty).unwrap_err().code(), "document_error");

        let broken = dir.path().join("broken.pdf");
        std::fs::write(&broken, b"not a pdf").unwrap();
        assert_eq!(load(&broken).unwrap_err().code(), "document_error");
    }

    #[test]
    fn splits_long_text_into_overlapping_chunks() {
        let paragraph = "Lumora Vault keeps every document on this computer. ".repeat(80);
        let chunks = chunk(&paragraph, FileKind::PlainText);
        assert!(chunks.len() > 2);
        assert!(chunks.iter().all(|c| c.chars().count() <= 1200));
        assert_eq!(chunk("short", FileKind::Markdown), vec!["short"]);
    }

    #[test]
    fn titles_fall_back_to_the_file_name() {
        assert_eq!(
            title_for(Path::new("/x/report.txt"), "body", FileKind::PlainText),
            "report.txt"
        );
    }
}
