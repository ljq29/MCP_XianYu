pub const WORKBENCH_PAGE_HTML: &str = r##"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>xianyu-mcp 工作台</title>
<style>
:root { color-scheme: light; }
* { box-sizing: border-box; }
body { margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "Microsoft YaHei", sans-serif; background: #f3f5f8; color: #1f2329; }
a { color: #1677ff; text-decoration: none; }
.topbar { background: #fff; border-bottom: 1px solid #e5e8ef; padding: 12px 24px; display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; position: sticky; top: 0; z-index: 10; }
.brand { font-size: 18px; font-weight: 700; display: flex; align-items: center; gap: 10px; }
.version-tag { font-size: 12px; font-weight: 500; color: #646a73; background: #f0f2f5; border-radius: 4px; padding: 2px 7px; }
.container { max-width: 1180px; margin: 24px auto; padding: 0 20px; }
.grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(340px, 1fr)); gap: 18px; }
.card { background: #fff; border: 1px solid #e5e8ef; border-radius: 10px; padding: 20px; box-shadow: 0 1px 3px rgba(0,0,0,0.04); }
.card h3 { margin: 0 0 14px; font-size: 16px; display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.card.wide { grid-column: 1 / -1; }
.login-wrap { min-height: calc(100vh - 65px); display: flex; align-items: center; justify-content: center; padding: 24px; }
.login-card { width: 100%; max-width: 400px; background: #fff; border: 1px solid #e5e8ef; border-radius: 12px; padding: 30px; box-shadow: 0 6px 24px rgba(31,35,41,0.06); }
.login-card h2 { margin: 0 0 6px; font-size: 20px; }
.login-sub { color: #646a73; font-size: 13px; margin: 0 0 22px; }
label.field-label { display: block; font-size: 13px; font-weight: 600; margin-bottom: 6px; }
input[type="password"], input[type="text"] { width: 100%; padding: 10px 12px; border: 1px solid #d0d5dd; border-radius: 6px; font-size: 14px; font-family: Consolas, monospace; }
input[type="password"]:focus { outline: none; border-color: #1677ff; box-shadow: 0 0 0 3px rgba(22,119,255,0.12); }
.checkbox-row { display: flex; align-items: center; gap: 6px; margin: 12px 0 18px; font-size: 13px; color: #646a73; }
button { cursor: pointer; font-size: 13px; border: 1px solid #d0d5dd; background: #fff; color: #1f2329; padding: 8px 14px; border-radius: 6px; transition: all .15s; font-weight: 500; }
button:hover:not(:disabled) { border-color: #1677ff; color: #1677ff; }
button:disabled { opacity: 0.55; cursor: not-allowed; }
button.primary { background: #1677ff; border-color: #1677ff; color: #fff; width: 100%; padding: 10px; font-size: 14px; }
button.primary:hover:not(:disabled) { background: #0958d9; color: #fff; }
button.primary-inline { background: #1677ff; border-color: #1677ff; color: #fff; }
button.primary-inline:hover:not(:disabled) { background: #0958d9; color: #fff; }
button.danger { color: #d4380d; border-color: #ffccc7; }
button.danger:hover:not(:disabled) { background: #fff1f0; border-color: #ff4d4f; color: #d4380d; }
button.confirm-danger { background: #cf1322; border-color: #cf1322; color: #fff; }
.btn-row { display: flex; flex-wrap: wrap; gap: 8px; margin: 10px 0; align-items: center; }
.badge { display: inline-block; font-size: 12px; padding: 2px 9px; border-radius: 999px; font-weight: 600; }
.badge.ok { background: #f6ffed; color: #389e0d; border: 1px solid #b7eb8f; }
.badge.err { background: #fff1f0; color: #cf1322; border: 1px solid #ffa39e; }
.badge.warn { background: #fffbe6; color: #d48806; border: 1px solid #ffe58f; }
.badge.muted { background: #f5f5f5; color: #595959; border: 1px solid #d9d9d9; }
.msg { margin-top: 10px; font-size: 13px; color: #646a73; line-height: 1.5; word-break: break-word; }
.msg.error { color: #cf1322; }
.msg.success { color: #389e0d; }
.kv { display: grid; grid-template-columns: auto 1fr; gap: 6px 14px; font-size: 13px; margin: 8px 0; }
.kv .k { color: #646a73; }
.kv .v { word-break: break-all; font-family: Consolas, monospace; }
.qr-box { text-align: center; margin: 12px 0; padding: 16px; background: #fafbfc; border: 1px dashed #d9d9d9; border-radius: 8px; }
.qr-img-wrap { position: relative; display: inline-block; background: #fff; padding: 10px; border-radius: 8px; border: 1px solid #eee; line-height: 0; }
.qr-img-wrap img { width: 200px; height: 200px; display: block; }
.qr-overlay { position: absolute; inset: 0; background: rgba(255,255,255,0.92); display: none; align-items: center; justify-content: center; flex-direction: column; font-size: 14px; color: #cf1322; font-weight: 600; line-height: 1.5; border-radius: 8px; }
table { width: 100%; border-collapse: collapse; font-size: 12px; margin-top: 8px; }
th, td { text-align: left; padding: 7px 8px; border-bottom: 1px solid #f0f0f0; vertical-align: top; word-break: break-word; }
th { color: #646a73; font-weight: 600; background: #fafbfc; }
pre { background: #f6f8fa; border: 1px solid #e5e8ef; border-radius: 6px; padding: 12px; font-family: Consolas, monospace; font-size: 12px; overflow-x: auto; white-space: pre-wrap; word-break: break-all; }
details summary { cursor: pointer; font-size: 13px; color: #1677ff; margin-top: 8px; }
.small { font-size: 12px; color: #8c8c8c; }
.hidden { display: none !important; }
.msg-item { padding: 8px 0; border-bottom: 1px solid #f0f0f0; font-size: 13px; }
.msg-item .meta { font-size: 12px; color: #8c8c8c; margin-bottom: 2px; }
</style>
</head>
<body>
<div class="topbar">
  <div class="brand">xianyu-mcp 工作台 <span id="top-version" class="version-tag">-</span></div>
  <div id="top-actions" class="hidden btn-row" style="margin:0">
    <span id="top-ego" class="badge muted">ego 检查中</span>
    <button id="btn-workbench-logout" type="button">退出工作台登录</button>
  </div>
</div>

<div id="login-view" class="login-wrap">
  <form id="login-form" class="login-card" autocomplete="off">
    <h2>登录工作台</h2>
    <p class="login-sub">输入 xianyu-mcp 的访问 Token 继续使用。Token 只会保存在当前浏览器存储中，不会写入网页源码。</p>
    <label class="field-label" for="token-input">MCP Token</label>
    <input type="password" id="token-input" placeholder="xy_..." autocomplete="off" required>
    <label class="checkbox-row"><input type="checkbox" id="remember-token"> 在这台设备上记住 Token（否则关闭标签页后需重新输入）</label>
    <button type="submit" class="primary" id="btn-login-submit">登录</button>
    <div id="login-error" class="msg error" role="alert"></div>
    <div class="msg small">提示：Token 可在 xianyu-mcp 启动窗口的 config.yaml（token 字段）或控制台启动摘要中找到。</div>
  </form>
</div>

<div id="app-view" class="container hidden">
  <div class="grid">
    <div class="card">
      <h3>闲鱼登录状态 <span id="login-badge" class="badge muted">未知</span></h3>
      <div class="kv">
        <span class="k">账号昵称</span><span class="v" id="login-nickname">-</span>
        <span class="k">检查时间</span><span class="v" id="login-checked-at">-</span>
      </div>
      <div class="btn-row">
        <button type="button" id="btn-refresh-login">刷新登录状态</button>
        <button type="button" class="primary-inline" id="btn-get-qr">获取 / 刷新二维码</button>
      </div>
      <div id="login-msg" class="msg"></div>
      <div class="qr-box hidden" id="qr-box">
        <div class="qr-img-wrap">
          <img id="qr-img" alt="闲鱼登录二维码">
          <div class="qr-overlay" id="qr-overlay"></div>
        </div>
        <div id="qr-status-text" class="msg"></div>
        <div id="qr-ttl-text" class="small">剩余有效期估计：<span id="qr-ttl">0</span>s</div>
      </div>
      <hr style="border:0;border-top:1px solid #f0f0f0;margin:18px 0 14px">
      <div class="btn-row" style="margin:0">
        <button type="button" class="danger" id="btn-logout-xianyu">下线闲鱼账号</button>
      </div>
      <div class="msg small">下线会清除 ego 浏览器共享的闲鱼/淘宝登录 Cookie，当前浏览器里的所有闲鱼 MCP 工具将退出登录。再次登录需重新扫码。</div>
      <div id="logout-msg" class="msg"></div>
    </div>

    <div class="card">
      <h3>服务与浏览器状态 <button type="button" id="btn-refresh-overview">刷新</button></h3>
      <div class="kv">
        <span class="k">服务版本</span><span class="v" id="svc-version">-</span>
        <span class="k">ego-bridge</span><span class="v" id="svc-ego">-</span>
        <span class="k">活跃 MCP 会话</span><span class="v" id="svc-sessions">-</span>
        <span class="k">MCP 接入地址</span><span class="v" id="svc-mcp-url">-</span>
        <span class="k">健康检查</span><span class="v"><a href="/healthz" target="_blank">打开 /healthz</a></span>
      </div>
      <div id="svc-ego-error" class="msg error"></div>
    </div>

    <div class="card">
      <h3>MCP 客户端配置</h3>
      <div class="msg small">把下面的配置加入客户端 <code>mcpServers</code>。默认隐藏真实 Token，点击按钮显示或复制。</div>
      <div class="btn-row">
        <button type="button" id="btn-toggle-snippet">显示完整配置</button>
        <button type="button" id="btn-copy-snippet">复制配置</button>
      </div>
      <pre id="mcp-snippet"></pre>
      <div id="snippet-msg" class="msg small"></div>
    </div>

    <div class="card wide">
      <h3>消息监听与待处理收件箱 <span class="small">只读预览</span></h3>
      <div class="kv">
        <span class="k">监听状态</span><span class="v" id="watch-summary">-</span>
        <span class="k">待处理消息数</span><span class="v" id="watch-pending">-</span>
      </div>
      <table id="conv-table">
        <thead><tr><th>商品 ID</th><th>卖家</th><th>待读</th><th>上次轮询</th><th>最近错误</th></tr></thead>
        <tbody></tbody>
      </table>
      <h3 style="margin-top:18px">最近待处理消息</h3>
      <div id="recent-messages" class="small">暂无待处理消息</div>
    </div>
  </div>
</div>

<script>
(function () {
  var STORAGE_KEY = 'xy_workbench_token';
  var token = '';
  var showFullSnippet = false;
  var qrPollTimer = null;
  var qrTtlTimer = null;
  var qrTtlLeft = 0;
  var autoRefreshCount = 0;
  var logoutConfirmTimer = null;

  function $(id) { return document.getElementById(id); }

  function getStoredToken() {
    try { return sessionStorage.getItem(STORAGE_KEY) || localStorage.getItem(STORAGE_KEY) || ''; } catch (e) { return ''; }
  }

  function storeToken(t, remember) {
    try {
      sessionStorage.setItem(STORAGE_KEY, t);
      if (remember) { localStorage.setItem(STORAGE_KEY, t); } else { localStorage.removeItem(STORAGE_KEY); }
    } catch (e) {}
  }

  function clearStoredToken() {
    try { sessionStorage.removeItem(STORAGE_KEY); localStorage.removeItem(STORAGE_KEY); } catch (e) {}
  }

  async function api(path, method, body) {
    var headers = { 'Authorization': 'Bearer ' + token };
    if (body !== undefined) headers['Content-Type'] = 'application/json';
    var resp = await fetch(path, { method: method, headers: headers, body: body !== undefined ? JSON.stringify(body) : undefined, cache: 'no-store' });
    if (resp.status === 401) {
      var err401 = new Error('Token 无效或已变更，请重新输入');
      err401.unauthorized = true;
      throw err401;
    }
    var data = null;
    try { data = await resp.json(); } catch (e) {}
    if (!resp.ok) {
      throw new Error((data && (data.message || data.error)) || ('请求失败 (HTTP ' + resp.status + ')'));
    }
    return data || {};
  }

  function setMsg(id, text, kind) {
    var el = $(id);
    el.textContent = text || '';
    el.className = 'msg' + (kind ? ' ' + kind : '');
  }

  function fmtTime(iso) {
    if (!iso) return '-';
    var d = new Date(iso);
    return isNaN(d.getTime()) ? String(iso) : d.toLocaleTimeString();
  }

  function showLogin(message) {
    stopQrPolling();
    stopLogoutConfirm();
    token = '';
    $('app-view').classList.add('hidden');
    $('top-actions').classList.add('hidden');
    $('login-view').classList.remove('hidden');
    $('login-error').textContent = message || '';
    $('token-input').focus();
  }

  function showApp() {
    $('login-view').classList.add('hidden');
    $('app-view').classList.remove('hidden');
    $('top-actions').classList.remove('hidden');
  }

  function buildSnippet(t) {
    return JSON.stringify({
      xianyu: { type: 'http', url: location.origin + '/mcp', headers: { Authorization: 'Bearer ' + t } }
    }, null, 2);
  }

  function renderSnippet() {
    $('mcp-snippet').textContent = buildSnippet(showFullSnippet ? token : '********');
    $('btn-toggle-snippet').textContent = showFullSnippet ? '隐藏 Token' : '显示完整配置';
  }

  async function enterApp() {
    var ov = await api('/api/workbench/overview', 'GET');
    renderOverview(ov);
    showApp();
    renderSnippet();
    refreshLoginState(false).catch(function (e) { setMsg('login-msg', e.message, 'error'); });
  }

  function renderOverview(ov) {
    $('top-version').textContent = 'v' + (ov.version || '-');
    $('svc-version').textContent = ov.version || '-';
    $('svc-mcp-url').textContent = location.origin + '/mcp';
    $('svc-sessions').textContent = String(ov.activeSessions != null ? ov.activeSessions : '-');
    var egoBadge = $('top-ego');
    if (ov.egoStatus === 'ok' || ov.egoStatus === 'unchecked') {
      $('svc-ego').textContent = ov.egoStatus === 'ok' ? '正常连接' : '就绪（按需连接）';
      egoBadge.className = 'badge ok';
      egoBadge.textContent = 'ego 正常';
      setMsg('svc-ego-error', '', '');
    } else {
      $('svc-ego').textContent = ov.egoStatus || '异常';
      egoBadge.className = 'badge err';
      egoBadge.textContent = 'ego 异常';
      setMsg('svc-ego-error', ov.egoError || 'ego-bridge 未连接或不可用');
    }
    var inbox = ov.inbox || {};
    var watcher = inbox.watcher || {};
    $('watch-summary').textContent = '运行中=' + (watcher.running ? '是' : '否') + '，轮询中=' + (watcher.polling ? '是' : '否') + '，间隔=' + (watcher.intervalMs || 0) + 'ms，监听数=' + (inbox.conversations ? inbox.conversations.length : 0) + '/' + (watcher.maxWatched || 10);
    $('watch-pending').textContent = String(inbox.pendingCount != null ? inbox.pendingCount : 0);
    var tbody = document.querySelector('#conv-table tbody');
    tbody.innerHTML = '';
    var convs = inbox.conversations || [];
    if (!convs.length) {
      var tr0 = document.createElement('tr');
      var td0 = document.createElement('td');
      td0.colSpan = 5;
      td0.textContent = '当前没有监听中的会话（使用 xianyu_watch_chat 或发消息后自动开始监听）';
      td0.className = 'small';
      tr0.appendChild(td0);
      tbody.appendChild(tr0);
    }
    convs.forEach(function (c) {
      var tr = document.createElement('tr');
      [c.itemId, c.sellerName || '-', String(c.pendingCount || 0), fmtTime(c.lastPolledAt), c.lastError || ''].forEach(function (val) {
        var td = document.createElement('td');
        td.textContent = val == null ? '-' : String(val);
        tr.appendChild(td);
      });
      tbody.appendChild(tr);
    });
    var box = $('recent-messages');
    box.innerHTML = '';
    var msgs = ov.recentMessages || [];
    if (!msgs.length) { box.textContent = '暂无待处理消息'; return; }
    msgs.forEach(function (m) {
      var div = document.createElement('div');
      div.className = 'msg-item';
      var meta = document.createElement('div');
      meta.className = 'meta';
      meta.textContent = (m.sender === 'me' ? '我' : (m.sellerName || '卖家')) + ' · 商品 ' + m.itemId + ' · ' + (m.time || fmtTime(m.receivedAt));
      var text = document.createElement('div');
      text.textContent = m.text || '';
      div.appendChild(meta);
      div.appendChild(text);
      box.appendChild(div);
    });
  }

  async function loadOverview() {
    try { renderOverview(await api('/api/workbench/overview', 'GET')); } catch (e) { if (e.unauthorized) handleUnauthorized(); }
  }

  function handleUnauthorized() {
    clearStoredToken();
    showLogin('Token 无效或已变更，请重新输入');
  }

  async function refreshLoginState(showText) {
    var btn = $('btn-refresh-login');
    btn.disabled = true;
    if (showText !== false) setMsg('login-msg', '正在检查登录状态...');
    try {
      var r = await api('/api/workbench/login-state', 'POST', {});
      applyLoginBadge(r.loggedIn, r.nickname, r.checkedAt);
      setMsg('login-msg', r.loggedIn ? '当前闲鱼会话处于登录状态。' : '当前未登录闲鱼，可点击“获取 / 刷新二维码”扫码登录。', r.loggedIn ? 'success' : '');
    } catch (e) {
      if (e.unauthorized) { handleUnauthorized(); return; }
      setMsg('login-msg', e.message, 'error');
    } finally {
      btn.disabled = false;
    }
  }

  function applyLoginBadge(loggedIn, nickname, checkedAt) {
    var badge = $('login-badge');
    badge.textContent = loggedIn ? '已登录' : '未登录';
    badge.className = 'badge ' + (loggedIn ? 'ok' : 'muted');
    $('login-nickname').textContent = loggedIn ? (nickname || '已登录账号') : '-';
    $('login-checked-at').textContent = fmtTime(checkedAt);
  }

  function stopQrPolling() {
    if (qrPollTimer) { clearTimeout(qrPollTimer); qrPollTimer = null; }
    if (qrTtlTimer) { clearInterval(qrTtlTimer); qrTtlTimer = null; }
  }

  function setQrOverlay(text) {
    var ov = $('qr-overlay');
    if (text) { ov.textContent = text; ov.style.display = 'flex'; } else { ov.style.display = 'none'; }
  }

  function startQrTtl(sec) {
    if (qrTtlTimer) clearInterval(qrTtlTimer);
    qrTtlLeft = Math.max(0, Number(sec || 120));
    $('qr-ttl').textContent = String(qrTtlLeft);
    qrTtlTimer = setInterval(function () {
      if (qrTtlLeft > 0) qrTtlLeft -= 1;
      $('qr-ttl').textContent = String(qrTtlLeft);
    }, 1000);
  }

  async function fetchNewQr(manual) {
    stopQrPolling();
    if (manual) autoRefreshCount = 0;
    var btn = $('btn-get-qr');
    btn.disabled = true;
    setMsg('qr-status-text', '正在生成二维码...');
    try {
      var r = await api('/api/workbench/qr', 'POST', { includeImage: true });
      if (r.status === 'verification_required') {
        setMsg('login-msg', r.message || '需要在 ego 浏览器窗口手动完成安全验证。', 'error');
        return;
      }
      $('qr-box').classList.remove('hidden');
      $('qr-img').src = 'data:image/png;base64,' + (r.imageBase64 || '');
      setQrOverlay('');
      setMsg('login-msg', '');
      setMsg('qr-status-text', '请用手机闲鱼 App 扫码（首页左上角“扫一扫”）');
      startQrTtl(r.expiresInSeconds || 120);
      scheduleQrStatusPoll(800);
    } catch (e) {
      if (e.unauthorized) { handleUnauthorized(); return; }
      setMsg('qr-status-text', e.message, 'error');
      setMsg('login-msg', '生成二维码失败：' + e.message, 'error');
    } finally {
      btn.disabled = false;
    }
  }

  function scheduleQrStatusPoll(delayMs) {
    if (qrPollTimer) clearTimeout(qrPollTimer);
    qrPollTimer = setTimeout(pollQrStatus, delayMs);
  }

  async function pollQrStatus() {
    try {
      var r = await api('/api/workbench/qr-status', 'POST', { timeoutSeconds: 6 });
      if (r.status === 'logged_in') {
        stopQrPolling();
        setQrOverlay('登录成功');
        setMsg('qr-status-text', '闲鱼登录成功！现在可以使用需要登录的功能了。', 'success');
        applyLoginBadge(true, null, r.checkedAt);
        refreshLoginState(false).catch(function () {});
        return;
      }
      if (r.status === 'expired') {
        stopQrPolling();
        setQrOverlay('二维码已失效');
        setMsg('qr-status-text', '二维码已过期。', 'error');
        if (autoRefreshCount < 1) {
          autoRefreshCount += 1;
          setMsg('login-msg', '二维码已过期，正在自动刷新一张新的二维码...');
          setTimeout(function () { fetchNewQr(false); }, 800);
        }
        return;
      }
      if (r.status === 'verification_required') {
        stopQrPolling();
        setQrOverlay('需要安全验证');
        setMsg('qr-status-text', '出现滑块/安全验证，请到 ego 浏览器窗口手动完成后再刷新二维码。', 'error');
        return;
      }
      if (r.status === 'no_active_qr') {
        setMsg('qr-status-text', '当前没有活动二维码，请点击“获取 / 刷新二维码”。');
        return;
      }
      if (r.status === 'scanned_waiting_confirm') {
        setQrOverlay('');
        setMsg('qr-status-text', '已扫码！请在手机闲鱼 App 上点击“确认登录”…');
        scheduleQrStatusPoll(600);
        return;
      }
      setMsg('qr-status-text', '等待扫码…（手机闲鱼 App 首页左上角“扫一扫”）');
      scheduleQrStatusPoll(1200);
    } catch (e) {
      if (e.unauthorized) { handleUnauthorized(); return; }
      setMsg('qr-status-text', '状态查询失败：' + e.message + '（3 秒后重试）', 'error');
      scheduleQrStatusPoll(3000);
    }
  }

  function stopLogoutConfirm() {
    if (logoutConfirmTimer) { clearTimeout(logoutConfirmTimer); logoutConfirmTimer = null; }
    var btn = $('btn-logout-xianyu');
    btn.textContent = '下线闲鱼账号';
    btn.classList.remove('confirm-danger');
  }

  async function onLogoutClick() {
    var btn = $('btn-logout-xianyu');
    if (btn.getAttribute('data-armed') !== '1') {
      btn.setAttribute('data-armed', '1');
      btn.textContent = '再次点击确认下线闲鱼（5 秒内有效）';
      btn.classList.add('confirm-danger');
      logoutConfirmTimer = setTimeout(function () {
        btn.removeAttribute('data-armed');
        stopLogoutConfirm();
      }, 5000);
      return;
    }
    btn.removeAttribute('data-armed');
    stopLogoutConfirm();
    btn.disabled = true;
    setMsg('logout-msg', '正在下线闲鱼账号...');
    try {
      var r = await api('/api/workbench/logout', 'POST', {});
      stopQrPolling();
      setQrOverlay('已下线');
      setMsg('qr-status-text', '闲鱼登录已退出');
      setMsg('logout-msg', r.message || '已完成下线。', r.loggedOut ? 'success' : 'error');
      applyLoginBadge(!!r.loggedIn, null, r.checkedAt);
      refreshLoginState(false).catch(function () {});
    } catch (e) {
      if (e.unauthorized) { handleUnauthorized(); return; }
      setMsg('logout-msg', '下线失败：' + e.message, 'error');
    } finally {
      btn.disabled = false;
    }
  }

  $('login-form').addEventListener('submit', async function (ev) {
    ev.preventDefault();
    var t = $('token-input').value.trim();
    if (!t) { $('login-error').textContent = '请输入 Token'; return; }
    $('btn-login-submit').disabled = true;
    $('login-error').textContent = '正在验证 Token...';
    token = t;
    try {
      storeToken(t, $('remember-token').checked);
      await enterApp();
      $('token-input').value = '';
      $('login-error').textContent = '';
    } catch (e) {
      clearStoredToken();
      showLogin(e.unauthorized ? 'Token 不正确，请检查 xianyu-mcp 的 token 后重试' : ('连接失败：' + e.message));
    } finally {
      $('btn-login-submit').disabled = false;
    }
  });

  $('btn-workbench-logout').addEventListener('click', function () {
    clearStoredToken();
    showLogin('已退出工作台登录（不影响闲鱼账号登录态）');
  });
  $('btn-refresh-login').addEventListener('click', function () { refreshLoginState(true); });
  $('btn-get-qr').addEventListener('click', function () { fetchNewQr(true); });
  $('btn-logout-xianyu').addEventListener('click', onLogoutClick);
  $('btn-refresh-overview').addEventListener('click', loadOverview);
  $('btn-toggle-snippet').addEventListener('click', function () { showFullSnippet = !showFullSnippet; renderSnippet(); });
  $('btn-copy-snippet').addEventListener('click', async function () {
    var text = buildSnippet(token);
    try {
      await navigator.clipboard.writeText(text);
      setMsg('snippet-msg', '已复制完整配置到剪贴板');
    } catch (e) {
      var ta = document.createElement('textarea');
      ta.value = text;
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      document.body.removeChild(ta);
      setMsg('snippet-msg', '已复制完整配置到剪贴板');
    }
  });

  (async function init() {
    var hash = location.hash || '';
    var m = /(?:^#|[&#])token=([^&]+)/.exec(hash);
    var initialToken = '';
    if (m) {
      initialToken = decodeURIComponent(m[1]);
      storeToken(initialToken, false);
      if (history.replaceState) { history.replaceState(null, document.title, location.pathname + location.search); }
    } else {
      initialToken = getStoredToken();
    }
    if (!initialToken) { showLogin(''); return; }
    token = initialToken;
    try {
      await enterApp();
    } catch (e) {
      clearStoredToken();
      showLogin(e.unauthorized ? 'Token 不正确，请重新输入' : ('无法连接服务：' + e.message));
    }
  })();
})();
</script>
</body>
</html>"##;
