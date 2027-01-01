//! Consume /setup-files locally. Never forward a callback code to the model.
use super::oauth::{OAuthClient, OAuthStore};

pub fn handle_setup_files_command(
    store: &mut OAuthStore,
    client: &mut dyn OAuthClient,
    email: &str,
    direct: bool,
    raw_text: &str,
) -> Option<String> {
    let mut words = raw_text.trim().splitn(2, char::is_whitespace);
    if words.next() != Some("/setup-files") {
        return None;
    }
    if !direct || email.trim().is_empty() {
        return Some("Use /setup-files in a verified direct message.".into());
    }
    let arg = words.next().unwrap_or_default().trim();
    Some(match arg{
        "revoke"=>match store.revoke(email,client){
            Ok(())=>"File authorization revoked.".into(),
            Err(_)=>"Revocation could not be confirmed. Check your Google account permissions.".into(),
        },
        _ if !store.client_secret_path().is_file()=>"File authorization is not configured.".into(),
        ""=>if store.load_user_credentials(email,client).is_ok(){"File delivery is active.".into()}else{"Run /setup-files start to authorize file delivery.".into()},
        "start"=>match store.get_auth_url(email,client){
            Ok(url)=>format!("Authorize file delivery at {url}\nReply here with /setup-files followed by the localhost callback URL."),
            Err(_)=>"Could not start file authorization.".into(),
        },
        code=>if store.exchange_auth_code(email,code,client).is_ok(){"File delivery authorized.".into()}
            else{"Authorization failed. Run /setup-files start again.".into()},
    })
}

crate::native::inputs::assign! {
    Body {
        set_thread ["thread"],
    }
}
