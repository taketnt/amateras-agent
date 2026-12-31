use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/media", "get_media").params(&[Param::new("path", Kind::Str, true)]),
    Route::new("GET", "/api/media/proxy", "proxy_remote_media").params(&[Param::new(
        "url",
        Kind::Str,
        true,
    )]),
    Route::new("GET", "/api/files", "list_managed_files").params(&[Param::new(
        "path",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/files/read", "read_managed_file").params(&[Param::new(
        "path",
        Kind::Str,
        true,
    )]),
    Route::new("POST", "/api/files/ticket", "issue_file_ticket")
        .surface("browser_files")
        .body("FileTicketRequest", true),
    Route::new("GET", "/api/files/download", "download_managed_file").params(&[Param::new(
        "path",
        Kind::Str,
        true,
    )]),
    Route::new("GET", "/api/files/stream", "stream_managed_file").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("session_id", Kind::Str, false),
    ]),
    Route::new("HEAD", "/api/files/stream", "stream_managed_file").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("session_id", Kind::Str, false),
    ]),
    Route::new("POST", "/api/files/upload", "upload_managed_file").body("ManagedFileUpload", true),
    Route::new(
        "POST",
        "/api/files/upload-stream",
        "upload_managed_file_stream",
    )
    .body("UploadFile", true)
    .params(&[Param::new("overwrite", Kind::Bool, false)]),
    Route::new("POST", "/api/files/mkdir", "create_managed_directory")
        .body("ManagedDirectoryCreate", true),
    Route::new("DELETE", "/api/files", "delete_managed_file").body("ManagedFileDelete", true),
    Route::new("GET", "/api/fs/list", "fs_list").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/fs/read-text", "fs_read_text").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("session_id", Kind::Str, false),
        Param::new("full", Kind::Bool, false),
        Param::new("full_html", Kind::Bool, false),
    ]),
    Route::new("POST", "/api/fs/write-text", "fs_write_text")
        .body("FsWriteText", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/fs/rename", "fs_rename")
        .body("FsRename", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/fs/read-data-url", "fs_read_data_url").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("session_id", Kind::Str, false),
    ]),
    Route::new("GET", "/api/fs/stat", "fs_stat").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("session_id", Kind::Str, false),
    ]),
    Route::new("GET", "/api/fs/download", "fs_download").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("session_id", Kind::Str, false),
    ]),
    Route::new("HEAD", "/api/fs/download", "fs_download").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("session_id", Kind::Str, false),
    ]),
    Route::new("GET", "/api/fs/git-root", "fs_git_root").params(&[
        Param::new("path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/fs/default-cwd", "fs_default_cwd").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
];
