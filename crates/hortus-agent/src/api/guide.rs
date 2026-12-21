use super::ApiGuideStatus;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::Path,
};

const LIMIT: usize = 32 * 1024;
const TRUNCATED: &str = "[Truncated: AGENTS.md exceeded 32 KB limit]";

pub(super) fn load(root: &Path) -> io::Result<(String, ApiGuideStatus)> {
    let path = root.join("AGENTS.md");
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(Default::default()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(error) => return Err(error),
    }
    let file = open_regular(&path)?;
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > LIMIT;
    bytes.truncate(LIMIT);
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap()
        }
        Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
    };
    let status = ApiGuideStatus {
        loaded: true,
        truncated,
        bytes_used: text.len() as u64,
    };
    let mut guide = text.to_owned();
    if truncated {
        guide.push_str("\n\n");
        guide.push_str(TRUNCATED);
    }
    Ok((guide, status))
}

/// Nonblocking open avoids waiting on a FIFO substituted between inspection and open.
pub(super) fn open_regular(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("note.not_file"));
    }
    Ok(file)
}
