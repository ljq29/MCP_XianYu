use base64::Engine as _;
use image::{GrayImage, ImageFormat, Luma};
use qrcode::QrCode;
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::path::{Path, PathBuf};

pub const LOGIN_QR_TTL_SECONDS: i64 = 120;
pub const MAX_LOGIN_STATUS_WAIT_SECONDS: i64 = 60;

#[derive(Debug, Clone, Default)]
pub struct LoginQrInput {
    pub include_image: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginQrResult {
    pub status: String,
    pub qr_text: Option<String>,
    pub terminal_qr: Option<String>,
    pub image_path: Option<String>,
    pub expires_in_seconds: i64,
    pub already_logged_in: bool,
    pub message: String,
    pub fetched_at: String,
}

#[derive(Debug, Clone)]
pub struct LoginQrOutput {
    pub result: LoginQrResult,
    pub png_base64: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct LoginStatusInput {
    pub timeout_seconds: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginStatusResult {
    pub status: String,
    pub logged_in: bool,
    pub last_qr_code_status: Option<String>,
    pub reason: Option<String>,
    pub checked_at: String,
}

pub fn render_terminal_qr(text: &str) -> Result<String, String> {
    let code = QrCode::new(text.as_bytes()).map_err(|e| format!("qr encode failed: {e}"))?;
    let size = code.width();
    let quiet = 4usize;
    let side = size + quiet * 2;
    let is_dark = |col: usize, row: usize| {
        if col < quiet || row < quiet || col >= quiet + size || row >= quiet + size {
            false
        } else {
            matches!(code[(col - quiet, row - quiet)], qrcode::Color::Dark)
        }
    };
    let mut lines = Vec::with_capacity(side.div_ceil(2));
    let mut y = 0usize;
    while y < side {
        let mut line = String::with_capacity(side);
        for x in 0..side {
            let top_light = !is_dark(x, y);
            let bottom_light = if y + 1 < side {
                !is_dark(x, y + 1)
            } else {
                true
            };
            let ch = match (top_light, bottom_light) {
                (true, true) => '█',
                (false, false) => ' ',
                (true, false) => '▀',
                (false, true) => '▄',
            };
            line.push(ch);
        }
        lines.push(line);
        y += 2;
    }
    Ok(lines.join("\n"))
}

pub fn render_qr_png(text: &str) -> Result<(Vec<u8>, String), String> {
    let code = QrCode::new(text.as_bytes()).map_err(|e| format!("qr encode failed: {e}"))?;
    let size = code.width();
    let quiet = 4usize;
    let scale = 8usize;
    let modules = size + quiet * 2;
    let pixels = modules * scale;
    let mut img = GrayImage::new(pixels as u32, pixels as u32);
    for py in 0..pixels {
        let row = py / scale;
        for px in 0..pixels {
            let col = px / scale;
            let dark = if col < quiet || row < quiet || col >= quiet + size || row >= quiet + size {
                false
            } else {
                matches!(code[(col - quiet, row - quiet)], qrcode::Color::Dark)
            };
            img.put_pixel(px as u32, py as u32, Luma([if dark { 0 } else { 255 }]));
        }
    }
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .map_err(|e| format!("png encode failed: {e}"))?;
    let bytes = cursor.into_inner();
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok((bytes, b64))
}

pub fn write_qr_png_file(bytes: &[u8]) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir();
    cleanup_stale_qr_files(&dir);
    let path = dir.join(format!(
        "xianyu-login-qr-{}-{}.png",
        chrono::Utc::now().format("%Y%m%d%H%M%S%3f"),
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::write(&path, bytes)
        .map_err(|e| format!("write qr png {} failed: {e}", path.display()))?;
    Ok(path)
}

fn cleanup_stale_qr_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("xianyu-login-qr-") || !name.ends_with(".png") {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .map(|age| age.as_secs() > 3600)
            .unwrap_or(false);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn build_login_qr_script() -> String {
    LOGIN_QR_SCRIPT.to_string()
}

pub fn build_login_status_script(timeout_seconds: i64) -> String {
    let secs = timeout_seconds.clamp(1, MAX_LOGIN_STATUS_WAIT_SECONDS);
    LOGIN_STATUS_SCRIPT.replace("__TIMEOUT_MS__", &(secs * 1000).to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginStateResult {
    pub logged_in: bool,
    pub nickname: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogoutResult {
    pub logged_out: bool,
    pub logged_in: bool,
    pub message: String,
    pub checked_at: String,
}

pub fn build_login_state_script() -> String {
    LOGIN_STATE_SCRIPT.to_string()
}

pub fn build_logout_script() -> String {
    LOGOUT_SCRIPT.to_string()
}

const LOGIN_STATE_SCRIPT: &str = r####"
async function findWorkbenchPage() {
  const pages = await task.pages();
  for (const p of pages) {
    if (p.label === "workbench-state") return p;
  }
  for (const p of pages) {
    try { if (await p.evaluate(() => window.name === "__xianyu_workbench__")) return p; } catch (e) {}
  }
  return await task.newPage();
}

const page = await findWorkbenchPage();
try {
  await page.goto("https://www.goofish.com/", { timeout: 30000 });
} catch (error) {
  const message = error && error.message ? String(error.message) : String(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}
await new Promise((r) => setTimeout(r, 2000));
return await page.evaluate(() => {
  try { window.name = "__xianyu_workbench__"; } catch (e) {}
  const cookies = document.cookie || "";
  const hasUnb = /(?:^|;\s*)unb=/.test(cookies);
  let nickname = null;
  const links = Array.from(document.querySelectorAll('a[href*="goofish.com/personal"]'));
  for (const a of links) {
    const r = a.getBoundingClientRect();
    const t = (a.innerText || a.textContent || "").trim();
    if (r.width > 0 && t && t.length < 40) { nickname = t; break; }
  }
  return { loggedIn: hasUnb, nickname: hasUnb ? nickname : null, url: location.href };
});
"####;

const LOGOUT_SCRIPT: &str = r####"
async function findWorkbenchPage() {
  const pages = await task.pages();
  for (const p of pages) {
    if (p.label === "workbench-state") return p;
  }
  for (const p of pages) {
    try { if (await p.evaluate(() => window.name === "__xianyu_workbench__")) return p; } catch (e) {}
  }
  return await task.newPage();
}

const page = await findWorkbenchPage();
try { await page.goto("https://www.goofish.com/", { timeout: 30000 }); } catch (e) {}
try { await page.cdp("Network.enable"); } catch (e) {}

const cookieNames = ["cookie2", "_tb_token_", "_nk_", "unb", "tracknick", "havana_lgc_exp", "sgcookie", "_l_g_", "lgc"];
const domains = [".goofish.com", "goofish.com", "www.goofish.com", "passport.goofish.com", ".taobao.com", "taobao.com", "login.taobao.com"];
let deletedCount = 0;
let failedCount = 0;
for (const name of cookieNames) {
  for (const domain of domains) {
    try {
      await page.cdp("Network.deleteCookies", { name, domain });
      deletedCount += 1;
    } catch (e) {
      failedCount += 1;
    }
  }
}
for (const origin of ["https://www.goofish.com", "https://passport.goofish.com"]) {
  try { await page.cdp("Storage.clearDataForOrigin", { origin, storageTypes: "cookies" }); } catch (e) {}
}

try {
  await page.goto("https://www.goofish.com/", { timeout: 30000 });
} catch (error) {
  const message = error && error.message ? String(error.message) : String(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}
await new Promise((r) => setTimeout(r, 3000));
const after = await page.evaluate(() => {
  try { window.name = "__xianyu_workbench__"; } catch (e) {}
  return { loggedIn: /(?:^|;\s*)unb=/.test(document.cookie || ""), url: location.href };
});
return { loggedIn: after.loggedIn, deletedCount, failedCount, url: after.url };
"####;

const LOGIN_QR_SCRIPT: &str = r####"
const MINI_LOGIN_URL = "https://passport.goofish.com/mini_login.htm?lang=zh_cn&appName=xianyu&appEntrance=web&styleType=vertical&bizParams=&notLoadSsoView=false&notKeepLogin=false&isMobile=false&qrCodeFirst=true&stie=77&rnd=" + Date.now();

async function resolveLoginPage() {
  const pages = await task.pages();
  for (const candidate of pages) {
    if (candidate.label === "login-qr") {
      return candidate;
    }
  }
  for (const candidate of pages) {
    let u = "";
    try { u = await candidate.url(); } catch (e) {}
    if (u.indexOf("passport.goofish.com/mini_login.htm") !== -1) {
      return candidate;
    }
  }
  return await task.newPage();
}

async function isCaptchaVisible() {
  return await page.evaluate(() => {
    const isVisible = (el) => {
      if (!el) return false;
      const r = el.getBoundingClientRect();
      const s = getComputedStyle(el);
      return r.width > 20 && r.height > 10 && s.display !== "none" && s.visibility !== "hidden";
    };
    const bodyText = document.body ? (document.body.innerText || "") : "";
    const hasSliderText = /请按住滑块|请拖动滑块|拖动到最右边|安全验证|验证一下/.test(bodyText);
    const captchaEl = document.querySelector('#baxia-smsLogin .nc_scale, .nc-container .nc_scale, [id^="nocaptcha-"] .nc-container, .baxia-container iframe');
    return hasSliderText && (captchaEl ? isVisible(captchaEl) : /二维码已失效/.test(bodyText) === false && !document.querySelector("#qrcode-img"));
  });
}

const page = await resolveLoginPage();
try {
  await page.goto(MINI_LOGIN_URL, { timeout: 30000 });
} catch (error) {
  const message = error && error.message ? String(error.message) : String(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}

await new Promise((r) => setTimeout(r, 2000));

const installTracker = async () => {
  await page.evaluate(() => {
    if (window.__xianyuQrTrackerInstalled) {
      if (window.__xianyuQrEvents) window.__xianyuQrEvents.length = 0;
      return;
    }
    window.__xianyuQrTrackerInstalled = true;
    window.__xianyuQrEvents = [];
    const pushEvent = (entry) => {
      try {
        const list = window.__xianyuQrEvents || (window.__xianyuQrEvents = []);
        list.push(Object.assign({ ts: Date.now() }, entry));
        if (list.length > 100) list.splice(0, list.length - 100);
      } catch (e) {}
    };
    window.__xianyuQrPush = pushEvent;

    const origOpen = XMLHttpRequest.prototype.open;
    const origSend = XMLHttpRequest.prototype.send;
    XMLHttpRequest.prototype.open = function (method, url) {
      this.__xianyuQrUrl = String(url || "");
      return origOpen.apply(this, [method, url].concat(Array.prototype.slice.call(arguments, 2)));
    };
    XMLHttpRequest.prototype.send = function (body) {
      const url = this.__xianyuQrUrl || "";
      if (url.indexOf("qrcode/generate") !== -1 || url.indexOf("qrcode/query") !== -1) {
        this.addEventListener("load", () => {
          try {
            const j = JSON.parse(this.responseText || "{}");
            const data = (j && j.content && j.content.data) || {};
            if (url.indexOf("generate") !== -1) {
              pushEvent({ kind: "generate", t: data.t != null ? String(data.t) : null, codeContent: data.codeContent || "", success: !!(j.content && j.content.success) });
            } else {
              let reqT = null;
              const m = /(?:^|&)t=([^&]+)/.exec(String(body || ""));
              if (m) { try { reqT = decodeURIComponent(m[1]); } catch (e) { reqT = m[1]; } }
              pushEvent({ kind: "query", t: reqT, status: data.qrCodeStatus || "", resultCode: data.resultCode });
            }
          } catch (e) {}
        });
      }
      return origSend.call(this, body);
    };

    if (window.fetch) {
      const origFetch = window.fetch;
      window.fetch = function (input, init) {
        const url = typeof input === "string" ? input : (input && input.url) || "";
        const isQr = url.indexOf("qrcode/generate") !== -1 || url.indexOf("qrcode/query") !== -1;
        const body = init && init.body ? String(init.body) : "";
        const p = origFetch.apply(this, arguments);
        if (isQr) {
          p.then((resp) => resp.clone().text().then((text) => {
            try {
              const j = JSON.parse(text || "{}");
              const data = (j && j.content && j.content.data) || {};
              if (url.indexOf("generate") !== -1) {
                pushEvent({ kind: "generate", t: data.t != null ? String(data.t) : null, codeContent: data.codeContent || "", success: !!(j.content && j.content.success) });
              } else {
                const m = /(?:^|&)t=([^&]+)/.exec(body);
                pushEvent({ kind: "query", t: m ? m[1] : null, status: data.qrCodeStatus || "", resultCode: data.resultCode });
              }
            } catch (e) {}
          })).catch(() => {});
        }
        return p;
      };
    }
  });
};

await installTracker();

const triggerQr = async () => {
  await page.evaluate(() => {
    try {
      if (window.events && typeof window.events.publish === "function") {
        window.events.publish("changeView", "qrcode");
        return;
      }
    } catch (e) {}
  });
};

await triggerQr();

const waitDeadline = Date.now() + 15000;
let found = null;
let refreshedOnce = false;
while (Date.now() < waitDeadline) {
  const state = await page.evaluate(() => {
    const events = (window.__xianyuQrEvents || []).filter((e) => e.kind === "generate" && e.codeContent);
    const gen = events.length ? events[events.length - 1] : null;
    const isVisible = (el) => {
      if (!el) return false;
      const r = el.getBoundingClientRect();
      return r.width > 20 && r.height > 10;
    };
    const bodyText = document.body ? (document.body.innerText || "") : "";
    const captchaEl = document.querySelector('#baxia-smsLogin .nc_scale, .nc-container .nc_scale, [id^="nocaptcha-"] .nc-container');
    const captcha = /请按住滑块|请拖动滑块|拖动到最右边/.test(bodyText) && captchaEl ? isVisible(captchaEl) : false;
    const unb = /(?:^|;\s*)unb=/.test(document.cookie || "");
    const qrcodeRoot = document.querySelector(".qrcode-login");
    return { gen, captcha, alreadyLoggedIn: unb, qrcodeText: qrcodeRoot ? qrcodeRoot.innerText.slice(0, 200) : "", url: location.href };
  });
  if (state.captcha && !state.gen) {
    return { status: "verification_required", alreadyLoggedIn: state.alreadyLoggedIn, pageUrl: state.url, reason: "login page requires slider/security verification in the ego browser window" };
  }
  if (state.gen) {
    found = state;
    break;
  }
  if (!refreshedOnce && Date.now() > waitDeadline - 10000) {
    refreshedOnce = true;
    try {
      await page.evaluate(() => {
        const els = Array.from(document.querySelectorAll("a, span, div, button"));
        const refresh = els.find((e) => e.children.length === 0 && /刷新/.test((e.textContent || "").trim()) && (e.textContent || "").trim().length <= 8);
        if (refresh) refresh.click();
      });
    } catch (e) {}
  }
  await new Promise((r) => setTimeout(r, 500));
}

if (!found) {
  if (await isCaptchaVisible()) {
    return { status: "verification_required", alreadyLoggedIn: false, reason: "login page requires slider/security verification in the ego browser window" };
  }
  const info = await page.evaluate(() => ({ url: location.href, body: document.body ? document.body.innerText.slice(0, 200) : "" }));
  return { status: "error", reason: "no QR generate response captured within 15s: " + info.body.slice(0, 120), pageUrl: info.url };
}

return {
  status: "ok",
  codeContent: found.gen.codeContent,
  t: found.gen.t,
  alreadyLoggedIn: !!found.alreadyLoggedIn,
  pageUrl: found.url,
};
"####;

const LOGIN_STATUS_SCRIPT: &str = r####"
const TIMEOUT_MS = __TIMEOUT_MS__;
const start = Date.now();

async function findTrackedLoginPage() {
  const pages = await task.pages();
  for (const candidate of pages) {
    if (candidate.label === "login-qr") return candidate;
  }
  for (const candidate of pages) {
    try {
      const tracked = await candidate.evaluate(() => !!window.__xianyuQrTrackerInstalled);
      if (tracked) return candidate;
    } catch (e) {}
  }
  for (const candidate of pages) {
    let u = "";
    try { u = await candidate.url(); } catch (e) {}
    if (u.indexOf("passport.goofish.com/") !== -1) return candidate;
  }
  return null;
}

const page = await findTrackedLoginPage();
if (!page) {
  const unbAnywhere = false;
  return { status: "no_active_qr", loggedIn: unbAnywhere, lastQrCodeStatus: null, reason: "no login page is open; call xianyu_get_login_qr first" };
}

const readOnce = async () => page.evaluate(() => {
  const events = window.__xianyuQrEvents || [];
  const gens = events.filter((e) => e.kind === "generate");
  const gen = gens.length ? gens[gens.length - 1] : null;
  let lastQuery = null;
  for (let i = events.length - 1; i >= 0; i--) {
    const e = events[i];
    if (e.kind !== "query") continue;
    if (!gen || !gen.t || !e.t || String(e.t) === String(gen.t)) {
      lastQuery = e;
      break;
    }
  }
  const cookies = document.cookie || "";
  const hasUnb = /(?:^|;\s*)unb=/.test(cookies);
  let url = location.href;
  const onPassport = /passport\.goofish\.com/.test(url);
  const qrcodeRoot = document.querySelector(".qrcode-login");
  const qrText = qrcodeRoot ? (qrcodeRoot.innerText || "") : "";
  const bodyText = document.body ? (document.body.innerText || "") : "";
  const isVisible = (el) => {
    if (!el) return false;
    const r = el.getBoundingClientRect();
    return r.width > 20 && r.height > 10;
  };
  const captchaEl = document.querySelector('#baxia-smsLogin .nc_scale, .nc-container .nc_scale, [id^="nocaptcha-"] .nc-container');
  const captcha = /请按住滑块|请拖动滑块|拖动到最右边/.test(bodyText) && captchaEl ? isVisible(captchaEl) : false;
  return {
    qrStatus: lastQuery ? lastQuery.status || null : null,
    qrEventAt: lastQuery ? lastQuery.ts : null,
    genAt: gen ? gen.ts : null,
    hasUnb,
    onPassport,
    url,
    expiredDom: /二维码已失效/.test(qrText || bodyText),
    scannedDom: /请在手机上确认登录|扫码成功/.test(qrText || bodyText),
    captcha,
  };
});

const mapState = (s) => {
  const raw = s.qrStatus;
  if (raw === "CONFIRMED" && s.hasUnb) {
    return { status: "logged_in", loggedIn: true, lastQrCodeStatus: raw, reason: "login confirmed and goofish session cookie is present" };
  }
  if (!s.onPassport && s.hasUnb && (!raw || raw === "CONFIRMED" || raw === "SCANED")) {
    return { status: "logged_in", loggedIn: true, lastQrCodeStatus: raw, reason: "login page navigated away from passport with active session cookie" };
  }
  if (raw === "EXPIRED" || s.expiredDom) {
    return { status: "expired", loggedIn: false, lastQrCodeStatus: raw || "EXPIRED", reason: "QR code expired; call xianyu_get_login_qr again for a fresh code" };
  }
  if (s.captcha) {
    return { status: "verification_required", loggedIn: false, lastQrCodeStatus: raw, reason: "security verification (slider/captcha) is blocking login in the ego browser window" };
  }
  if (raw === "SCANED" || s.scannedDom) {
    return { status: "scanned_waiting_confirm", loggedIn: false, lastQrCodeStatus: raw || "SCANED", reason: "user scanned the QR code; waiting for confirmation on the phone" };
  }
  return { status: "waiting_scan", loggedIn: false, lastQrCodeStatus: raw, reason: "waiting for user to scan with Xianyu App" };
};

let last = null;
while (true) {
  try {
    const s = await readOnce();
    last = mapState(s);
    if (last.status === "logged_in" || last.status === "expired" || last.status === "verification_required" || last.status === "scanned_waiting_confirm") {
      return last;
    }
  } catch (e) {
    await new Promise((r) => setTimeout(r, 1000));
    continue;
  }
  if (Date.now() - start >= TIMEOUT_MS) {
    break;
  }
  await new Promise((r) => setTimeout(r, 1000));
}
return last || { status: "no_active_qr", loggedIn: false, lastQrCodeStatus: null, reason: "login status check timed out" };
"####;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_qr_has_uniform_columns_and_block_borders() {
        let url = "https://passport.goofish.com/qrcodeCheck.htm?lgToken=1ac620d7bf91872e4775c2b54c7262247_0000000&_from=havana";
        let art = render_terminal_qr(url).unwrap();
        let lines: Vec<&str> = art.lines().collect();
        assert!(lines.len() >= 15);
        let width = lines[0].chars().count();
        for line in &lines {
            assert_eq!(line.chars().count(), width);
            assert!(line.starts_with('█'));
            assert!(line.ends_with('█'));
        }
    }

    #[test]
    fn png_render_decodes_as_png_and_writes_file() {
        let url =
            "https://passport.goofish.com/qrcodeCheck.htm?lgToken=abc123_0000000&_from=havana";
        let (bytes, b64) = render_qr_png(url).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert!(b64.starts_with("iVBOR"));
        let path = write_qr_png_file(&bytes).unwrap();
        assert!(path.exists());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn logout_script_is_scoped_never_profile_wide() {
        let s = build_logout_script();
        assert!(s.contains("Network.deleteCookies"));
        assert!(!s.contains("clearBrowserCookies"));
        assert!(!s.contains("Network.clearBrowserCache"));
        assert!(!s.contains("Storage.clearCookies"));
    }

    #[test]
    fn status_script_clamps_timeout() {
        let s = build_login_status_script(999);
        assert!(s.contains(&format!(
            "const TIMEOUT_MS = {};",
            MAX_LOGIN_STATUS_WAIT_SECONDS * 1000
        )));
        let s2 = build_login_status_script(5);
        assert!(s2.contains("const TIMEOUT_MS = 5000;"));
    }
}
