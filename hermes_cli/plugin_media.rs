//! Profile-local media results and explicitly authorized SDK requests.
use super::plugin_sdk::services::{Service, Services};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Debug, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub provider: String,
}
pub struct SpeechAudio {
    pub paths: Vec<String>,
    pub provider: String,
    pub voice_compatible: bool,
}
pub struct NativeImage {
    pub text: String,
    pub data_url: String,
    pub summary: String,
}

fn field(v: &Value, key: &str) -> Result<String, &'static str> {
    v[key]
        .as_str()
        .map(str::to_owned)
        .ok_or("invalid media result")
}

pub fn transcript(reply: &Value) -> Result<Transcript, &'static str> {
    if reply["success"] != true {
        return Err("transcription failed");
    }
    Ok(Transcript {
        text: field(reply, "transcript").or_else(|_| field(reply, "text"))?,
        provider: field(reply, "provider")?,
    })
}

pub fn speech_audio(reply: &Value) -> Result<SpeechAudio, &'static str> {
    if reply["success"] != true {
        return Err("synthesis failed");
    }
    let paths = reply["file_paths"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("missing audio files")?
        .iter()
        .map(|s| {
            s.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or("invalid audio path")
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SpeechAudio {
        paths,
        provider: field(reply, "provider")?,
        voice_compatible: reply["voice_compatible"] == true,
    })
}

pub fn native_image(reply: &Value) -> Result<NativeImage, &'static str> {
    if reply["_multimodal"] != true {
        return Err("native vision unavailable");
    }
    let parts = reply["content"]
        .as_array()
        .filter(|v| v.len() == 2)
        .ok_or("invalid image content")?;
    let data_url = field(&parts[1]["image_url"], "url")?;
    if !data_url.starts_with("data:image/") {
        return Err("inline image required");
    }
    Ok(NativeImage {
        text: field(&parts[0], "text")?,
        data_url,
        summary: field(reply, "text_summary")?,
    })
}

pub fn stream_pcm(
    chunks: impl IntoIterator<Item = Vec<u8>>,
    rate: u32,
    mut interrupted: impl FnMut() -> bool,
    mut receive: impl FnMut(&[u8], u32) -> bool,
) -> Result<bool, &'static str> {
    let mut delivered = false;
    for chunk in chunks {
        if interrupted() {
            break;
        }
        if chunk.is_empty() {
            continue;
        }
        if rate == 0 {
            return Err("invalid sample rate");
        }
        delivered = true;
        if !receive(&chunk, rate) {
            break;
        }
    }
    Ok(delivered)
}

pub struct PluginMedia<'a> {
    pub services: Services<'a>,
    pub home: &'a Path,
}

impl PluginMedia<'_> {
    fn invoke(&self, args: &Value) -> Result<Value, &'static str> {
        if !self.home.is_absolute()
            || self.services.profile_home()?.as_str().map(Path::new) != Some(self.home)
        {
            return Err("wrong media owner");
        }
        self.services.invoke(Service::Media, args)
    }

    pub fn settings(&self) -> Result<Value, &'static str> {
        let data = self.invoke(&json!({"action":"settings"}))?;
        let mut out = json!({});
        for key in [
            "transcription_provider",
            "language",
            "synthesis_provider",
            "voice",
            "wake_phrase",
        ] {
            out[key] = json!(data[key].as_str());
        }
        out["transcription_enabled"] = json!(data["transcription_enabled"] == true);
        out["wake_surfaces"] = json!(["cli", "tui", "gui"]
            .into_iter()
            .filter(|&s| data["wake_surfaces"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == s)))
            .collect::<Vec<_>>());
        Ok(out)
    }

    pub fn transcribe_local(
        &self,
        path: &Path,
        model: Option<&str>,
    ) -> Result<Transcript, &'static str> {
        if !path.is_absolute() || self.settings()?["transcription_enabled"] != true {
            return Err("local transcription unavailable");
        }
        transcript(&self.invoke(
            &json!({"action":"transcribe_local","path":path,"model":model,"source":"plugin"}),
        )?)
    }

    pub fn max_inbound_bytes(&self) -> Result<u64, &'static str> {
        Ok(self
            .invoke(&json!({"action":"max_inbound_bytes"}))?
            .as_u64()
            .unwrap_or(0))
    }

    pub fn save_inbound(
        &self,
        data: &[u8],
        filename: &str,
        mime: &str,
        kind: &str,
    ) -> Result<Value, &'static str> {
        if !matches!(kind, "image" | "video" | "audio" | "document")
            || filename.contains(['/', '\\'])
            || matches!(filename, "" | "." | "..")
            || filename.contains(char::is_control)
            || data.is_empty()
            || data.len() as u64 > self.max_inbound_bytes()?
        {
            return Err("invalid attachment");
        }
        self.invoke(&json!({"action":"save_inbound","data":data,"filename":filename,"mime_type":mime,"kind":kind}))
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Transcript {
        text,
        provider,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    NativeImage {
        text,
        data_url,
        summary,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Reply {
        error,
        file_paths,
        multimodal ["_multimodal"],
        provider,
        success,
        transcript,
    }
}

crate::native::inputs::required! {
    Image {
        image_url,
    }
    Reply {
        content,
        text_summary,
    }
    Text {
        text,
    }
}

crate::native::inputs::checks! {
    Reply {
        has_success ["success"] truthy,
        multimodal_is_not_true ["_multimodal"] ne => true,
        success_is_not_true ["success"] ne => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_delivery_without_replaying_pcm() {
        let mut count = 0;
        assert!(stream_pcm(
            [vec![], vec![1], vec![2]],
            16000,
            || false,
            |_, _| {
                count += 1;
                false
            }
        )
        .unwrap());
        assert_eq!(count, 1);
        assert!(native_image(&json!({"_multimodal":false})).is_err());
        assert!(speech_audio(&json!({"success":true,"file_paths":[""]})).is_err());
    }
}
