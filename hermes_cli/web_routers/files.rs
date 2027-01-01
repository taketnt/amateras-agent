use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/media", "get_media")
        .router("files")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/media/proxy", "proxy_remote_media")
        .router("files")
        .params(&[Param::new("url", Kind::Str, true)]),
    Route::new("GET", "/api/files", "list_managed_files")
        .router("files")
        .params(&[Param::new("path", Kind::Str, false)]),
    Route::new("GET", "/api/files/read", "read_managed_file")
        .router("files")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("POST", "/api/files/ticket", "issue_file_ticket")
        .router("files")
        .surface("browser_files")
        .body("FileTicketRequest", true),
    Route::new("GET", "/api/files/download", "download_managed_file")
        .router("files")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/files/stream", "stream_managed_file")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("HEAD", "/api/files/stream", "stream_managed_file")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("POST", "/api/files/upload", "upload_managed_file")
        .router("files")
        .body("ManagedFileUpload", true),
    Route::new(
        "POST",
        "/api/files/upload-stream",
        "upload_managed_file_stream",
    )
    .router("files")
    .body("UploadFile", true)
    .form(&[
        Param::new("path", Kind::Str, true),
        Param::new("overwrite", Kind::Bool, false).fallback("true"),
    ]),
    Route::new("POST", "/api/files/mkdir", "create_managed_directory")
        .router("files")
        .body("ManagedDirectoryCreate", true),
    Route::new("DELETE", "/api/files", "delete_managed_file")
        .router("files")
        .body("ManagedFileDelete", true),
    Route::new("GET", "/api/fs/list", "fs_list")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/read-text", "fs_read_text")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
            Param::new("full", Kind::Bool, false).fallback("false"),
            Param::new("full_html", Kind::Bool, false).fallback("false"),
        ]),
    Route::new("POST", "/api/fs/write-text", "fs_write_text")
        .router("files")
        .body("FsWriteText", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/fs/rename", "fs_rename")
        .router("files")
        .body("FsRename", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/fs/read-data-url", "fs_read_data_url")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/stat", "fs_stat")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/download", "fs_download")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("HEAD", "/api/fs/download", "fs_download")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("session_id", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/git-root", "fs_git_root")
        .router("files")
        .params(&[
            Param::new("path", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/fs/default-cwd", "fs_default_cwd")
        .router("files")
        .params(&[Param::new("profile", Kind::Str, false)]),
];

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_CWD", InputType::Text, None)]
};

pub fn lookup_media_content_types(key: &str) -> Option<&'static str> {
    match key {
        ".png" => Some("image/png"),
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".gif" => Some("image/gif"),
        ".webp" => Some("image/webp"),
        ".svg" => Some("image/svg+xml"),
        ".bmp" => Some("image/bmp"),
        ".ico" => Some("image/x-icon"),
        _ => None,
    }
}

pub const ORDERED_HOME_ONLY_STORES: &[&str] = &["backend_migration", "backend_migration.json"];

pub fn lookup_chat_media_mimes(key: &str) -> Option<&'static str> {
    match key {
        ".wav" => Some("audio/wav"),
        ".mp3" => Some("audio/mpeg"),
        ".m4a" => Some("audio/mp4"),
        ".aac" => Some("audio/aac"),
        ".ogg" | ".oga" | ".opus" => Some("audio/ogg"),
        ".flac" => Some("audio/flac"),
        ".weba" => Some("audio/webm"),
        ".mp4" | ".m4v" => Some("video/mp4"),
        ".mov" => Some("video/quicktime"),
        ".webm" => Some("video/webm"),
        ".mkv" => Some("video/x-matroska"),
        ".avi" => Some("video/x-msvideo"),
        ".mpeg" | ".mpg" => Some("video/mpeg"),
        _ => None,
    }
}

pub fn matches_streamable_media_extensions(value: &str) -> bool {
    matches!(
        value,
        ".avi"
            | ".flac"
            | ".m4a"
            | ".mkv"
            | ".mov"
            | ".mp3"
            | ".mp4"
            | ".ogg"
            | ".opus"
            | ".wav"
            | ".webm"
    )
}

pub const ORDERED_MEDIA_PROXY_ALLOWED_HOSTS: &[&str] = &[
    "fal.media",
    "fal.run",
    "v3.fal.media",
    "storage.googleapis.com",
    "*.fal.media",
    "*.fal.run",
];

pub fn lookup_fs_mime_types(key: &str) -> Option<&'static str> {
    match key {
        ".avi" => Some("video/x-msvideo"),
        ".bmp" => Some("image/bmp"),
        ".flac" => Some("audio/flac"),
        ".gif" => Some("image/gif"),
        ".jpeg" | ".jpg" => Some("image/jpeg"),
        ".m4a" => Some("audio/mp4"),
        ".mkv" => Some("video/x-matroska"),
        ".mov" => Some("video/quicktime"),
        ".mp3" => Some("audio/mpeg"),
        ".mp4" => Some("video/mp4"),
        ".ogg" => Some("audio/ogg"),
        ".opus" => Some("audio/ogg; codecs=opus"),
        ".png" => Some("image/png"),
        ".svg" => Some("image/svg+xml"),
        ".wav" => Some("audio/wav"),
        ".webm" => Some("video/webm"),
        ".webp" => Some("image/webp"),
        _ => None,
    }
}

pub const MEDIA_MAX_BYTES: usize = 25 * 1024 * 1024;
pub const LINK_CHAIN_MAX_HOPS: usize = 40;
pub const FS_TEXT_SOURCE_MAX_BYTES: usize = 64 * 1024 * 1024;
pub const FS_TEXT_PREVIEW_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const FS_TEXT_WRITE_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MEDIA_PROXY_TIMEOUT_S: f64 = 20.0;
pub const MEDIA_PROXY_MAX_REDIRECTS: usize = 3;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Terminal {
        backend || "local",
        cwd,
    }
}

crate::native::inputs::required! {
    Item {
        name,
    }
    Listing {
        entries,
    }
    Stored {
        path,
    }
    Validators {
        etag ["ETag"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    CfgTerminal {
        cwd,
    }
}

crate::native::inputs::assign! {
    Listing {
        set_entries ["entries"],
    }
    RunKwargs {
        set_creationflags ["creationflags"],
    }
    Terminal {
        set_cwd ["cwd"],
    }
}

crate::native::inputs::normalized! {
    Terminal {
        backend_strip_lower ["backend"] trim_lower true true => "local",
    }
}
