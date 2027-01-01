//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "browser-cdp",
    {
      "name": "browser_cdp",
      "description": "Send a raw Chrome DevTools Protocol (CDP) command. Escape hatch for browser operations the other browser tools don't cover.\n\n**Requires a reachable CDP endpoint.** Available when the user has run '/browser connect' to attach to a running Chrome, Brave, Chromium, or Edge browser, or when 'browser.cdp_url' is set in config.yaml. Not currently wired up for cloud backends (Browserbase, Browser Use, Firecrawl) — those expose CDP per session but live-session routing is a follow-up. If the tool is in your toolset at all, a CDP endpoint is already reachable.\n\n**CDP method reference:** https://chromedevtools.github.io/devtools-protocol/ — use an available documentation lookup or extraction tool on a method's URL (e.g. '/tot/Page/#method-handleJavaScriptDialog') to look up parameters and return shape.\n\n**Common patterns:**\n- List tabs: method='Target.getTargets', params={}\n- Handle a native JS dialog: method='Page.handleJavaScriptDialog', params={'accept': true, 'promptText': ''}, target_id=<tabId>\n- Get all cookies: method='Network.getAllCookies', params={}\n- Eval in a specific tab: method='Runtime.evaluate', params={'expression': '...', 'returnByValue': true}, target_id=<tabId>\n- Set viewport for a tab: method='Emulation.setDeviceMetricsOverride', params={'width': 1280, 'height': 720, 'deviceScaleFactor': 1, 'mobile': false}, target_id=<tabId>\n\n**Usage rules:**\n- Browser-level methods (Target.*, Browser.*, Storage.*): omit target_id and frame_id.\n- Page-level methods (Page.*, Runtime.*, DOM.*, Emulation.*, Network.* scoped to a tab): pass target_id from Target.getTargets.\n- **Cross-origin iframe scope** (Runtime.evaluate inside an OOPIF, Page.* targeting a frame target, etc.): pass a frame_id from Page.getFrameTree. This routes through the CDP supervisor's live connection — the only reliable way on Browserbase where stateless CDP calls hit signed-URL expiry.\n- Each stateless call (without frame_id) is independent — sessions and event subscriptions do not persist between calls. For stateful workflows, prefer the dedicated browser tools or use frame_id routing.",
      "parameters": {
        "type": "object",
        "properties": {
          "method": {
            "type": "string",
            "description": "CDP method name, e.g. 'Target.getTargets', 'Runtime.evaluate', 'Page.handleJavaScriptDialog'."
          },
          "params": {
            "type": "object",
            "properties": {},
            "additionalProperties": true,
            "description": "Method-specific parameters as a JSON object. Omit or pass {} for methods that take no parameters."
          },
          "target_id": {
            "type": "string",
            "description": "Optional. Target/tab ID from Target.getTargets result (each entry's 'targetId'). Use for page-level methods at the top-level tab scope. Mutually exclusive with frame_id."
          },
          "frame_id": {
            "type": "string",
            "description": "Optional. Out-of-process iframe (OOPIF) frame id from Page.getFrameTree. When set, routes the call through the CDP supervisor's live session for that iframe. Essential for Runtime.evaluate inside cross-origin iframes, especially on Browserbase where fresh per-call CDP connections can't keep up with signed URL rotation. For same-origin iframes, use parent contentWindow/contentDocument from Runtime.evaluate at the top-level page instead."
          },
          "timeout": {
            "type": "number",
            "default": 30,
            "description": "Timeout in seconds.",
            "maximum": 300
          }
        },
        "required": [
          "method"
        ]
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[Registration {
            name: "browser_cdp",
            icon: "🧪",
            compatibility: &[],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

pub fn matches_cdp_private_page_allowed_methods(value: &str) -> bool {
    matches!(
        value,
        "Browser.getVersion"
            | "Target.getTargets"
            | "Target.attachToTarget"
            | "Target.detachFromTarget"
            | "Target.createTarget"
            | "Target.activateTarget"
            | "Target.closeTarget"
            | "Page.navigate"
            | "Page.reload"
            | "Page.stopLoading"
    )
}

pub fn matches_cdp_non_fetching_methods(value: &str) -> bool {
    matches!(
        value,
        "Network.setBlockedURLs"
            | "Network.setRequestInterception"
            | "Fetch.enable"
            | "Page.handleJavaScriptDialog"
            | "Network.setCookie"
            | "Network.setCookies"
            | "Network.deleteCookies"
            | "Storage.setCookies"
    )
}

pub fn prefix_originless_page_prefixes(value: &str) -> bool {
    [
        "about:",
        "chrome:",
        "chrome-untrusted:",
        "chrome-search:",
        "devtools:",
        "edge:",
        "brave:",
    ]
    .iter()
    .any(|part| value.starts_with(part))
}

crate::native::inputs::fields! {
    Args {
        frame_id,
        method => "",
        params,
        target_id,
        timeout => 30.0,
    }
    Msg {
        id,
        result => {},
    }
    Params {
        expression || "",
        url || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        base64_encoded ["base64Encoded"],
    }
}

crate::native::inputs::required! {
    Msg {
        error,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Acted {
        type_field ["type"],
    }
    FrameInfo {
        session_id,
    }
    Kw {
        task_id,
    }
    Tree {
        children || [],
        top,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_target_id ["target_id"],
    }
    Req {
        set_session_id ["sessionId"],
    }
}

crate::native::inputs::checks! {
    Acted {
        type_is_page ["type"] eq => "page",
    }
    Value {
        base64_encoded_is_true ["base64Encoded"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Params {
        url_strip ["url"] trim true true => "",
        url_strip_lower ["url"] trim_lower true true => "",
    }
}
