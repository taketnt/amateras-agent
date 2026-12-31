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
