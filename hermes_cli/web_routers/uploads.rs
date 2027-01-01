use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("POST", "/api/chat/file-upload", "upload_chat_file")
        .router("uploads")
        .surface("browser_files")
        .body("UploadFile", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::inputs::assign! {
    Result {
        set_staged_upload ["staged_upload"],
    }
}
