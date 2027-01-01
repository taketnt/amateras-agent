use amateras_agent::hermes_cli::web_routers::uploads::{
    clip_type,
    StreamKind::{Audio, Video},
};
use amateras_agent::hermes_cli::web_upload_limit::*;

mod audio {
    use super::*;
    #[test]
    fn wav() {
        assert_eq!(clip_type(".wav", None).unwrap(), "audio/wav")
    }
    #[test]
    fn mp3() {
        assert_eq!(clip_type(".mp3", None).unwrap(), "audio/mpeg")
    }
    #[test]
    fn m4a() {
        assert_eq!(clip_type(".m4a", None).unwrap(), "audio/mp4")
    }
    #[test]
    fn aac() {
        assert_eq!(clip_type(".aac", None).unwrap(), "audio/aac")
    }
    #[test]
    fn ogg() {
        assert_eq!(clip_type(".ogg", None).unwrap(), "audio/ogg")
    }
    #[test]
    fn oga() {
        assert_eq!(clip_type(".oga", None).unwrap(), "audio/ogg")
    }
    #[test]
    fn opus() {
        assert_eq!(clip_type(".opus", None).unwrap(), "audio/ogg")
    }
    #[test]
    fn flac() {
        assert_eq!(clip_type(".flac", None).unwrap(), "audio/flac")
    }
    #[test]
    fn weba() {
        assert_eq!(clip_type(".weba", None).unwrap(), "audio/webm")
    }
    #[test]
    fn aiff() {
        assert_eq!(clip_type(".aiff", None).unwrap(), "audio/aiff")
    }
    #[test]
    fn aif() {
        assert_eq!(clip_type(".aif", None).unwrap(), "audio/aif")
    }
    #[test]
    fn amr() {
        assert_eq!(clip_type(".amr", None).unwrap(), "audio/amr")
    }
}

mod video {
    use super::*;
    #[test]
    fn mp4() {
        assert_eq!(clip_type(".mp4", None).unwrap(), "video/mp4")
    }
    #[test]
    fn m4v() {
        assert_eq!(clip_type(".m4v", None).unwrap(), "video/mp4")
    }
    #[test]
    fn mov() {
        assert_eq!(clip_type(".mov", None).unwrap(), "video/quicktime")
    }
    #[test]
    fn webm() {
        assert_eq!(clip_type(".webm", None).unwrap(), "video/webm")
    }
    #[test]
    fn mkv() {
        assert_eq!(clip_type(".mkv", None).unwrap(), "video/x-matroska")
    }
    #[test]
    fn avi() {
        assert_eq!(clip_type(".avi", None).unwrap(), "video/x-msvideo")
    }
    #[test]
    fn mpeg() {
        assert_eq!(clip_type(".mpeg", None).unwrap(), "video/mpeg")
    }
    #[test]
    fn mpg() {
        assert_eq!(clip_type(".mpg", None).unwrap(), "video/mpeg")
    }
    #[test]
    fn threegp() {
        assert_eq!(clip_type(".3gp", None).unwrap(), "video/3gp")
    }
    #[test]
    fn wmv() {
        assert_eq!(clip_type(".wmv", None).unwrap(), "video/wmv")
    }
    #[test]
    fn flv() {
        assert_eq!(clip_type(".flv", None).unwrap(), "video/flv")
    }
}

mod probe {
    use super::*;
    #[test]
    fn audio_mp4() {
        assert_eq!(clip_type(".mp4", Some(Audio)).unwrap(), "audio/mp4")
    }
    #[test]
    fn audio_webm() {
        assert_eq!(clip_type(".webm", Some(Audio)).unwrap(), "audio/webm")
    }
    #[test]
    fn audio_matroska() {
        assert_eq!(clip_type(".mkv", Some(Audio)).unwrap(), "audio/x-matroska")
    }
    #[test]
    fn video_ogg() {
        assert_eq!(clip_type(".ogg", Some(Video)).unwrap(), "video/ogg")
    }
    #[test]
    fn audio_three() {
        assert_eq!(clip_type(".3gp", Some(Audio)).unwrap(), "audio/3gp")
    }
    #[test]
    fn video_mp4() {
        assert_eq!(clip_type(".mp4", Some(Video)).unwrap(), "video/mp4")
    }
    #[test]
    fn unchanged_mp3() {
        assert_eq!(clip_type(".mp3", Some(Video)).unwrap(), "audio/mpeg")
    }
    #[test]
    fn unchanged_mov() {
        assert_eq!(clip_type(".mov", Some(Audio)).unwrap(), "video/quicktime")
    }
    #[test]
    fn unchanged_opus() {
        assert_eq!(clip_type(".opus", Some(Video)).unwrap(), "audio/ogg")
    }
    #[test]
    fn blank() {
        assert_eq!(clip_type("", Some(Audio)), Err(400))
    }
    #[test]
    fn dot() {
        assert_eq!(clip_type(".", Some(Audio)), Err(400))
    }
    #[test]
    fn no_dot() {
        assert_eq!(clip_type("mp3", Some(Audio)), Err(400))
    }
    #[test]
    fn exe() {
        assert_eq!(clip_type(".exe", Some(Audio)), Err(400))
    }
    #[test]
    fn html() {
        assert_eq!(clip_type(".html", Some(Audio)), Err(400))
    }
    #[test]
    fn image() {
        assert_eq!(clip_type(".gif", Some(Audio)), Err(400))
    }
    #[test]
    fn uppercase() {
        assert_eq!(clip_type(".MP3", Some(Audio)), Err(400))
    }
    #[test]
    fn trailing() {
        assert_eq!(clip_type(".mp3 ", Some(Audio)), Err(400))
    }
    #[test]
    fn control() {
        assert_eq!(clip_type(".mp3\n", Some(Audio)), Err(400))
    }
    #[test]
    fn escape() {
        assert_eq!(clip_type(".mp4/audio", Some(Audio)), Err(400))
    }
    #[test]
    fn mime() {
        assert_eq!(clip_type("audio/mpeg", Some(Audio)), Err(400))
    }
    #[test]
    fn param() {
        assert_eq!(clip_type(".wav;test", Some(Audio)), Err(400))
    }
    #[test]
    fn double() {
        assert_eq!(clip_type(".mp4.mp3", Some(Audio)), Err(400))
    }
    #[test]
    fn unsupported() {
        assert_eq!(clip_type(".m3u8", Some(Audio)), Err(400))
    }
    #[test]
    fn file() {
        assert_eq!(clip_type("name.wav", Some(Audio)), Err(400))
    }
}

mod body_caps {
    use super::*;
    #[test]
    fn file() {
        assert_eq!(
            body_limit(true, "http", "POST", "/api/chat/file-upload", ""),
            Some(WEBAPP_ATTACHMENT_MAX_BYTES + 64 * 1024)
        )
    }
    #[test]
    fn media() {
        assert_eq!(
            body_limit(true, "http", "POST", "/api/chat/media-upload", ""),
            Some(CHAT_MEDIA_BODY_MAX_BYTES)
        )
    }
    #[test]
    fn image() {
        assert_eq!(
            body_limit(true, "http", "POST", "/api/chat/image-upload", ""),
            Some(CHAT_IMAGE_BODY_MAX_BYTES)
        )
    }
    #[test]
    fn prefix() {
        assert_eq!(
            body_limit(true, "http", "POST", "/app/api/chat/media-upload", "/app"),
            Some(CHAT_MEDIA_BODY_MAX_BYTES)
        )
    }
    #[test]
    fn hidden() {
        assert_eq!(
            body_limit(false, "http", "POST", "/api/chat/media-upload", ""),
            None
        )
    }
    #[test]
    fn read() {
        assert_eq!(
            body_limit(true, "http", "GET", "/api/chat/media-upload", ""),
            None
        )
    }
    #[test]
    fn socket() {
        assert_eq!(
            body_limit(true, "websocket", "POST", "/api/chat/media-upload", ""),
            None
        )
    }
    #[test]
    fn other() {
        assert_eq!(
            body_limit(true, "http", "POST", "/api/chat/media-upload/raw", ""),
            None
        )
    }
    #[test]
    fn framing() {
        assert_eq!(
            CHAT_MEDIA_BODY_MAX_BYTES,
            4 * CHAT_MEDIA_MAX_BYTES.div_ceil(3) + 65536
        );
        assert_eq!(
            CHAT_IMAGE_BODY_MAX_BYTES,
            4 * CHAT_IMAGE_MAX_BYTES.div_ceil(3) + 65536
        )
    }
}
