(() => {
  const hasTauri = Boolean(window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke);

  async function invoke(cmd, args = {}) {
    if (!hasTauri) {
      throw new Error("当前为浏览器静态预览模式，请在 MiyaLink.exe 桌面端运行");
    }
    return window.__TAURI__.core.invoke(cmd, args);
  }

  async function listen(event, cb) {
    if (hasTauri && window.__TAURI__.event && window.__TAURI__.event.listen) {
      return window.__TAURI__.event.listen(event, cb);
    }
    return () => {};
  }

  const state = {
    status: {
      connected: false,
      connecting: false,
      active_node_id: null,
      active_node_name: null,
      active_node_host: null,
      active_node_protocol: null,
      listen_addr: "127.0.0.1:7749",
      sysproxy_active: false,
      routing_mode: "smart",
      uptime_secs: 0,
      tx_bps: 0,
      rx_bps: 0,
      tx_total: 0,
      rx_total: 0,
      last_latency_ms: null,
      hysteria_ready: false,
      hysteria_path: null,
      version: "0.6.2",
    },
    settings: {
      listen_port: 7749,
      auto_sysproxy: true,
      allow_lan: false,
      routing_mode: "smart",
      active_node_id: null,
      hysteria_path: "",
      bridge_endpoint: "http://127.0.0.1:18920",
    },
    nodes: [],
    logs: [],
    activeTab: "overview",
    protoFilter: "all",
    searchQuery: "",
    pendingUpdate: null,
    connectError: false,
    theme: "light",
    rxHistory: new Array(20).fill(0),
    txHistory: new Array(20).fill(0),
  };

  const $ = (id) => document.getElementById(id);

  let toastTimer = null;
  function showToast(msg, type = "ok") {
    const el = $("toast");
    if (!el) return;
    el.textContent = msg;
    el.className = `toast ${type}`;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.add("hidden"), 3200);
  }

  function fmtBytes(n) {
    const v = Number(n || 0);
    if (v < 1024) return `${v} B`;
    if (v < 1024 * 1024) return `${(v / 1024).toFixed(1)} KB`;
    if (v < 1024 * 1024 * 1024) return `${(v / 1024 / 1024).toFixed(2)} MB`;
    return `${(v / 1024 / 1024 / 1024).toFixed(2)} GB`;
  }

  function fmtBps(n) {
    return `${fmtBytes(n)}/s`;
  }

  function fmtUptime(secs) {
    const s = Math.max(0, Number(secs || 0));
    const h = String(Math.floor(s / 3600)).padStart(2, "0");
    const m = String(Math.floor((s % 3600) / 60)).padStart(2, "0");
    const r = String(s % 60).padStart(2, "0");
    return `${h}:${m}:${r}`;
  }

  function protoLabel(p) {
    const map = {
      miyawire: "MiyaWire",
      hysteria2: "Hysteria2",
      socks5: "SOCKS5",
      http: "HTTP",
    };
    return map[p] || p || "--";
  }

  function escHtml(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function buildSparklinePoints(series) {
    const maxVal = Math.max(1024, ...series);
    const stepX = 120 / Math.max(1, series.length - 1);
    return series
      .map((v, i) => {
        const x = (i * stepX).toFixed(1);
        const y = (20 - Math.min(1, v / maxVal) * 18).toFixed(1);
        return `${x},${y}`;
      })
      .join(" ");
  }

  function switchTab(tab) {
    state.activeTab = tab;
    document.querySelectorAll(".nav-item").forEach((btn) => {
      const active = btn.dataset.tab === tab;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", active ? "true" : "false");
    });
    document.querySelectorAll(".page").forEach((sec) => {
      sec.classList.toggle("active", sec.id === `page-${tab}`);
    });
  }

  function applyTheme(theme) {
    const next = theme === "dark" ? "dark" : "light";
    state.theme = next;
    document.documentElement.dataset.theme = next;
    try {
      localStorage.setItem("miyalink_theme", next);
    } catch {}
    const isDark = next === "dark";
    const lbl = $("themeToggleLabel");
    if (lbl) lbl.textContent = isDark ? "白天" : "夜间";
    const sun = $("themeSunIcon");
    const moon = $("themeMoonIcon");
    if (sun) sun.classList.toggle("hidden", !isDark);
    if (moon) moon.classList.toggle("hidden", isDark);
    document.querySelectorAll("#settingsThemeSegmented .seg-btn").forEach((b) => {
      b.classList.toggle("active", b.dataset.theme === next);
    });
  }

  function renderStatus() {
    const st = state.status;
    const ver = st.version || "0.6.2";
    $("sidebarVersion").textContent = `Windows · v${ver}`;
    $("aboutVersion").textContent = `v${ver}`;

    const listenAddr = st.listen_addr || "127.0.0.1:7749";
    $("sidebarListenAddr").textContent = listenAddr;
    $("heroListenAddr").textContent = listenAddr;

    const hy2Ready = Boolean(st.hysteria_ready);
    $("sidebarHy2State").textContent = hy2Ready ? "已就绪" : "未安装";
    $("sidebarHy2State").className = `mono kv-val ${hy2Ready ? "sage-text" : "ochre-text"}`;
    $("overviewHy2State").textContent = hy2Ready ? "已就绪" : "未安装";
    $("overviewHy2State").className = `mono kv-strong ${hy2Ready ? "sage-text" : "ochre-text"}`;
    $("settingsHy2Status").textContent = hy2Ready ? "已就绪" : "未找到";
    $("settingsHy2Path").textContent = st.hysteria_path || "未检测到 hysteria.exe";

    const dotClass = st.connected ? "dot connected" : st.connecting ? "dot connecting" : "dot";
    $("sidebarDot").className = dotClass;
    $("sidebarStatusText").textContent = st.connected
      ? "已连接 · 隧道运行中"
      : st.connecting
        ? "正在建立加密隧道…"
        : "未连接";

    const ringState = st.connected
      ? "connected"
      : st.connecting
        ? "connecting"
        : state.connectError
          ? "error"
          : "idle";
    $("ringWrap").dataset.s = ringState;
    $("powerBtn").disabled = Boolean(st.connecting);
    $("powerBtn").setAttribute("aria-pressed", st.connected ? "true" : "false");
    $("powerStateLabel").textContent = st.connected
      ? "已连接"
      : st.connecting
        ? "连接中"
        : state.connectError
          ? "连接失败"
          : "未连接";
    $("ringTxt").textContent = st.connected
      ? fmtUptime(st.uptime_secs)
      : st.connecting
        ? "握手中…"
        : state.connectError
          ? "点击重试"
          : "点击连接";

    const badge = $("heroStateBadge");
    badge.className = `state-badge${st.connected ? " active" : st.connecting ? " connecting" : ""}`;
    $("heroStateBadgeText").textContent = st.connected
      ? "TUNNEL ACTIVE"
      : st.connecting
        ? "CONNECTING"
        : "STANDBY";

    const nodeName = st.active_node_name || "尚未选择节点";
    $("heroNodeName").textContent = nodeName;
    $("heroProtoTag").textContent = protoLabel(st.active_node_protocol);
    $("heroNodeMeta").textContent = st.active_node_host
      ? `${st.active_node_host}${st.connected ? " · 加密隧道运行中" : " · 点击左侧按钮连接"}`
      : "请先在「节点与云主机」导入或添加节点";
    $("ruleProxyTarget").textContent = st.active_node_name ? `PROXY · ${st.active_node_name}` : "PROXY · 当前节点";

    const sysChip = $("sysproxyChip");
    sysChip.textContent = st.sysproxy_active ? "系统代理：已接管" : "系统代理：未启用";
    sysChip.className = `sys-chip${st.sysproxy_active ? " ok" : ""}`;

    // Telemetry + sparklines
    state.rxHistory.push(Number(st.rx_bps || 0));
    state.rxHistory.shift();
    state.txHistory.push(Number(st.tx_bps || 0));
    state.txHistory.shift();

    $("metricRxBps").textContent = fmtBps(st.rx_bps);
    $("metricTxBps").textContent = fmtBps(st.tx_bps);
    $("sparkRx").setAttribute("points", buildSparklinePoints(state.rxHistory));
    $("sparkTx").setAttribute("points", buildSparklinePoints(state.txHistory));
    $("metricTotalTraffic").textContent = `${fmtBytes(st.rx_total)} ↓ / ${fmtBytes(st.tx_total)} ↑`;

    const latStr = st.last_latency_ms != null ? `${st.last_latency_ms} ms` : "-- ms";
    $("metricLatencyUptime").textContent = `${latStr} · ${fmtUptime(st.uptime_secs)}`;

    const isSmart = st.routing_mode !== "global";
    $("metricModeVal").textContent = isSmart ? "智能分流" : "全局代理";
    $("metricModeSub").textContent = isSmart ? "国内直连 · 海外代理" : "全部流量经由代理隧道";
    $("overviewModePill").textContent = isSmart ? "SMART" : "GLOBAL";
    $("splitModeBadge").textContent = isSmart ? "SMART SPLIT" : "GLOBAL PROXY";
    document.querySelectorAll("#routingSegmented .seg-btn").forEach((b) => {
      const act = b.dataset.mode === (isSmart ? "smart" : "global");
      b.classList.toggle("active", act);
      b.setAttribute("aria-selected", act ? "true" : "false");
    });

    const hasHy2Node = state.nodes.some((n) => n.protocol === "hysteria2");
    $("hy2WarnBanner").classList.toggle("hidden", !hasHy2Node || hy2Ready);
  }

  function latencyClass(ms) {
    if (ms == null) return "";
    if (ms <= 120) return "good";
    return "warn";
  }

  function renderNodes() {
    const nodes = state.nodes;
    const activeId = state.status.active_node_id || state.settings.active_node_id;
    const connected = state.status.connected;

    $("navNodeCount").textContent = String(nodes.length);
    $("filterAllCount").textContent = String(nodes.length);

    // Summary strip
    const probed = nodes.filter((n) => n.latency_ms != null);
    $("summaryNodeTotal").textContent = `${nodes.length}`;
    $("summaryNodeReady").textContent = probed.length ? `${probed.length} / ${nodes.length} 已测通` : "READY";

    if (probed.length) {
      const best = [...probed].sort((a, b) => a.latency_ms - b.latency_ms)[0];
      $("summaryBestNode").textContent = best.name;
      $("summaryBestPing").textContent = `${best.latency_ms} ms`;
    } else {
      $("summaryBestNode").textContent = nodes[0] ? nodes[0].name : "--";
      $("summaryBestPing").textContent = "-- ms";
    }

    const counts = { miyawire: 0, hysteria2: 0, socks5: 0, http: 0 };
    nodes.forEach((n) => {
      if (counts[n.protocol] != null) counts[n.protocol] += 1;
    });
    const parts = [];
    if (counts.miyawire) parts.push(`MiyaWire ${counts.miyawire}`);
    if (counts.hysteria2) parts.push(`Hy2 ${counts.hysteria2}`);
    if (counts.socks5) parts.push(`SOCKS5 ${counts.socks5}`);
    if (counts.http) parts.push(`HTTP ${counts.http}`);
    $("summaryProtoBreakdown").textContent = parts.length ? parts.join(" · ") : "暂无节点";

    // Quick Node Switcher (Overview)
    const qList = $("quickNodeList");
    if (!nodes.length) {
      qList.innerHTML = `<div class="muted" style="padding:18px 14px;text-align:center;">暂无节点，点击右上角「+ 导入节点」粘贴 hy2:// / socks5:// / http:// / miyalink:// 链接即可使用。</div>`;
    } else {
      qList.innerHTML = nodes.slice(0, 6).map((n) => {
        const isSel = n.id === activeId;
        const lat = n.latency_ms != null ? `${n.latency_ms} ms` : "--";
        return `
          <button type="button" class="quick-node-row${isSel ? " selected" : ""}" data-select-id="${escHtml(n.id)}">
            <span class="qn-left">
              <span class="node-radio"><span class="node-radio-dot"></span></span>
              <span class="qn-name">${escHtml(n.name)}</span>
              <span class="proto-chip mono">${escHtml(protoLabel(n.protocol))}</span>
            </span>
            <span class="qn-right">
              <span class="qn-host mono">${escHtml(n.host)}:${n.port}</span>
              <span class="ping-pill mono ${latencyClass(n.latency_ms)}">${escHtml(lat)}</span>
            </span>
          </button>`;
      }).join("");
    }

    // Benchmark bars on Speedtest page
    const benchBox = $("nodeBenchBars");
    if (!nodes.length) {
      benchBox.innerHTML = `<div class="muted-sm">导入节点并测延迟后，将在此对比各节点链路表现。</div>`;
    } else {
      benchBox.innerHTML = nodes.map((n) => {
        const ms = n.latency_ms;
        const pct = ms == null ? 12 : Math.max(15, Math.min(96, Math.round(100 - ms / 3.2)));
        const fillCls = ms == null ? "" : ms <= 90 ? "sage" : ms <= 180 ? "" : "ochre";
        return `
          <div class="bench-item">
            <div class="bench-head">
              <span>${escHtml(n.name)} <span class="muted-sm mono">(${escHtml(protoLabel(n.protocol))})</span></span>
              <span class="mono ${ms != null && ms <= 120 ? "sage-text" : "muted"}">${ms != null ? `${ms} ms` : "未测延迟"}</span>
            </div>
            <div class="bench-track">
              <div class="bench-fill ${fillCls}" style="width:${pct}%"></div>
            </div>
          </div>`;
      }).join("");
    }

    // Filtered Table on Nodes page
    const q = state.searchQuery.trim().toLowerCase();
    const filtered = nodes.filter((n) => {
      if (state.protoFilter !== "all" && n.protocol !== state.protoFilter) return false;
      if (q && !`${n.name} ${n.host}:${n.port} ${n.source || ""}`.toLowerCase().includes(q)) return false;
      return true;
    });

    const tbody = $("nodeTableBody");
    const empty = $("nodeEmptyState");
    if (!nodes.length) {
      tbody.innerHTML = "";
      empty.classList.remove("hidden");
    } else {
      empty.classList.add("hidden");
      if (!filtered.length) {
        tbody.innerHTML = `<tr><td colspan="6" class="muted" style="text-align:center;padding:24px;">没有匹配当前筛选条件的节点</td></tr>`;
      } else {
        tbody.innerHTML = filtered.map((n) => {
          const isSel = n.id === activeId;
          const isConn = isSel && connected;
          const lat = n.latency_ms != null ? `${n.latency_ms} ms` : "--";
          const dotCls = isConn ? "row-dot connected" : isSel ? "row-dot active" : "row-dot";
          return `
            <tr class="${isSel ? "row-active" : ""}">
              <td>
                <div class="node-cell">
                  <span class="${dotCls}"></span>
                  <span>${escHtml(n.name)}</span>
                </div>
              </td>
              <td><span class="proto-chip mono">${escHtml(protoLabel(n.protocol))}</span></td>
              <td class="mono muted">${escHtml(n.host)}:${n.port}</td>
              <td class="muted">${escHtml(n.source || "自建节点")}</td>
              <td><span class="ping-pill mono ${latencyClass(n.latency_ms)}">${escHtml(lat)}</span></td>
              <td class="text-right">
                <div class="btn-row" style="justify-content:flex-end;">
                  <button type="button" class="btn ${isConn ? "btn-sage" : "btn-paper"} btn-sm" data-connect-id="${escHtml(n.id)}">${isConn ? "已连接" : "连接"}</button>
                  <button type="button" class="btn btn-ghost btn-sm" data-edit-id="${escHtml(n.id)}">编辑</button>
                  <button type="button" class="btn btn-danger-ghost btn-sm" data-del-id="${escHtml(n.id)}">删除</button>
                </div>
              </td>
            </tr>`;
        }).join("");
      }
    }

    const hasHy2Node = nodes.some((n) => n.protocol === "hysteria2");
    $("hy2WarnBanner").classList.toggle("hidden", !hasHy2Node || state.status.hysteria_ready);
  }

  function renderSettings() {
    const s = state.settings;
    $("setListenPort").value = s.listen_port || 7749;
    $("setAutoSysproxy").checked = Boolean(s.auto_sysproxy);
    $("setAllowLan").checked = Boolean(s.allow_lan);
    $("setHy2Path").value = s.hysteria_path || "";
  }

  function renderLogs() {
    const box = $("logContainer");
    if (!state.logs.length) {
      box.innerHTML = `<div class="muted-sm">暂无日志输出</div>`;
      return;
    }
    box.innerHTML = state.logs.map((l) => `
      <div class="log-line">
        <span class="log-ts">${escHtml(l.timestamp)}</span>
        <span class="log-lvl ${escHtml(l.level)}">[${escHtml(l.level)}]</span>
        <span>${escHtml(l.message)}</span>
      </div>`).join("");
    box.scrollTop = box.scrollHeight;
  }

  function openModal(id) {
    $(id).classList.remove("hidden");
  }

  function closeModal(id) {
    $(id).classList.add("hidden");
  }

  function toggleProtocolFields() {
    const proto = $("nodeProtocol").value;
    $("miyawireExtraFields").classList.toggle("hidden", proto !== "miyawire");
    $("hy2ExtraFields").classList.toggle("hidden", proto !== "hysteria2");
    $("tlsSniWrap").classList.toggle("hidden", proto !== "miyawire" && proto !== "hysteria2");
    $("nodeAuthLabel").textContent = proto === "miyawire"
      ? "MiyaWire PSK 认证密钥"
      : proto === "hysteria2"
        ? "Hysteria2 认证密码"
        : "认证凭据（可选，user:pass）";
  }

  function openManualModal(node = null) {
    $("manualModalTitle").textContent = node ? "编辑节点" : "手动添加节点";
    $("nodeEditId").value = node ? node.id : "";
    $("nodeName").value = node ? node.name : "";
    $("nodeProtocol").value = node ? node.protocol : "miyawire";
    $("nodeHost").value = node ? node.host : "";
    $("nodePort").value = node ? node.port : 443;
    $("nodeAuth").value = node ? node.auth : "";
    $("nodeSni").value = node ? node.sni : "";
    $("nodeWsPath").value = node ? (node.ws_path || "") : "";
    $("nodeCertSha256").value = node ? (node.cert_sha256 || "") : "";
    $("nodeObfs").value = node ? node.obfs : "";
    $("nodeObfsPass").value = node ? node.obfs_password : "";
    $("nodeInsecure").checked = node ? Boolean(node.insecure) : false;
    toggleProtocolFields();
    openModal("manualModal");
  }

  async function checkUpdatesSilent(notifyWhenLatest = false) {
    try {
      const res = await invoke("check_updates");
      $("updateMsg").textContent = res.message;
      if (res.has_update && res.download_url) {
        state.pendingUpdate = res;
        $("restartUpdateLabel").textContent = `v${res.latest_version} · Restart to Update`;
        $("restartUpdateBtn").classList.remove("hidden");
      } else {
        state.pendingUpdate = null;
        $("restartUpdateBtn").classList.add("hidden");
      }
      if (notifyWhenLatest || res.has_update) {
        showToast(res.message, "ok");
      }
    } catch (e) {
      if (notifyWhenLatest) showToast(String(e), "err");
    }
  }

  async function handleDownloadHy2(btn) {
    const oldText = btn.textContent;
    btn.disabled = true;
    btn.textContent = "下载中...";
    try {
      const path = await invoke("download_hysteria_core");
      showToast(`Hysteria2 核心已就绪：${path}`, "ok");
    } catch (e) {
      showToast(String(e), "err");
    } finally {
      btn.disabled = false;
      btn.textContent = oldText;
    }
  }

  async function copyListenAddr() {
    const addr = state.status.listen_addr || "127.0.0.1:7749";
    try {
      await navigator.clipboard.writeText(`http://${addr}`);
      showToast(`已复制代理地址 http://${addr}`, "ok");
    } catch {
      showToast(`代理地址: http://${addr}`, "ok");
    }
  }

  function bindEvents() {
    document.querySelectorAll(".nav-item").forEach((btn) => {
      btn.addEventListener("click", () => switchTab(btn.dataset.tab));
    });

    document.querySelectorAll("[data-close]").forEach((btn) => {
      btn.addEventListener("click", () => closeModal(btn.dataset.close));
    });

    // Power connect/disconnect
    $("powerBtn").addEventListener("click", async () => {
      state.connectError = false;
      try {
        if (state.status.connected) {
          state.status = await invoke("disconnect_node");
          showToast("已断开代理并还原系统代理", "ok");
        } else {
          state.status.connecting = true;
          renderStatus();
          state.status = await invoke("connect_node", { nodeId: state.status.active_node_id || null });
          showToast(`已连接 ${state.status.active_node_name || ""}`, "ok");
        }
        renderStatus();
        renderNodes();
      } catch (e) {
        state.status.connecting = false;
        state.connectError = true;
        renderStatus();
        showToast(String(e), "err");
      }
    });

    // Routing mode segmented control
    document.querySelectorAll("#routingSegmented .seg-btn").forEach((btn) => {
      btn.addEventListener("click", async () => {
        try {
          state.status = await invoke("set_routing_mode", { mode: btn.dataset.mode });
          state.settings.routing_mode = btn.dataset.mode;
          renderStatus();
        } catch (e) {
          showToast(String(e), "err");
        }
      });
    });

    // Copy local proxy address
    $("copyListenBtn").addEventListener("click", copyListenAddr);
    $("sidebarCopyAddr").addEventListener("click", copyListenAddr);

    // Quick speedtest shortcuts
    $("quickSpeedtestBtn").addEventListener("click", () => switchTab("speedtest"));
    $("metricLatencyCard").addEventListener("click", () => switchTab("speedtest"));

    // Theme toggle (Overview header + Settings segmented)
    $("themeToggleBtn").addEventListener("click", () => {
      applyTheme(state.theme === "dark" ? "light" : "dark");
    });
    document.querySelectorAll("#settingsThemeSegmented .seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => applyTheme(btn.dataset.theme));
    });

    // Crimson "Restart to Update" pill
    $("restartUpdateBtn").addEventListener("click", async () => {
      if (!state.pendingUpdate || !state.pendingUpdate.download_url) return;
      const btn = $("restartUpdateBtn");
      btn.disabled = true;
      $("restartUpdateLabel").textContent = "正在下载新版本...";
      try {
        await invoke("download_and_restart_update", {
          downloadUrl: state.pendingUpdate.download_url,
        });
      } catch (e) {
        btn.disabled = false;
        $("restartUpdateLabel").textContent = `v${state.pendingUpdate.latest_version} · Restart to Update`;
        showToast(String(e), "err");
      }
    });

    // Quick node actions
    const openImp = () => {
      $("importTextarea").value = "";
      $("importFeedback").classList.add("hidden");
      openModal("importModal");
    };
    $("quickImportBtn").addEventListener("click", openImp);
    $("openImportModalBtn").addEventListener("click", openImp);
    $("emptyImportBtn").addEventListener("click", openImp);
    $("quickGoNodesBtn").addEventListener("click", () => switchTab("nodes"));
    $("openManualModalBtn").addEventListener("click", () => openManualModal(null));
    $("emptyManualBtn").addEventListener("click", () => openManualModal(null));
    $("nodeProtocol").addEventListener("change", toggleProtocolFields);

    $("quickNodeList").addEventListener("click", async (ev) => {
      const item = ev.target.closest("[data-select-id]");
      if (!item) return;
      const id = item.dataset.selectId;
      try {
        state.status = await invoke("select_node", { nodeId: id, reconnectIfConnected: true });
        state.settings.active_node_id = id;
        renderStatus();
        renderNodes();
      } catch (e) {
        showToast(String(e), "err");
      }
    });

    // Protocol filter & search on Nodes page
    document.querySelectorAll("#protoFilterBar .seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.protoFilter = btn.dataset.proto;
        document.querySelectorAll("#protoFilterBar .seg-btn").forEach((b) => {
          b.classList.toggle("active", b === btn);
        });
        renderNodes();
      });
    });

    $("nodeSearchInput").addEventListener("input", (ev) => {
      state.searchQuery = ev.target.value || "";
      renderNodes();
    });

    // Import & Manual Save
    $("confirmImportBtn").addEventListener("click", async () => {
      const raw = $("importTextarea").value.trim();
      if (!raw) {
        showToast("请先粘贴节点链接或 JSON", "err");
        return;
      }
      try {
        const res = await invoke("import_nodes", { rawText: raw });
        state.nodes = res.nodes;
        renderNodes();
        renderStatus();
        if (res.errors && res.errors.length) {
          const fb = $("importFeedback");
          fb.textContent = `新增 ${res.imported} 个，跳过 ${res.skipped} 个。\n解析提示：\n${res.errors.join("\n")}`;
          fb.classList.remove("hidden");
        } else {
          closeModal("importModal");
          showToast(`导入成功：新增 ${res.imported} 个节点（跳过重复 ${res.skipped} 个）`, "ok");
        }
      } catch (e) {
        showToast(String(e), "err");
      }
    });

    $("confirmManualBtn").addEventListener("click", async () => {
      const input = {
        id: $("nodeEditId").value || null,
        name: $("nodeName").value.trim(),
        protocol: $("nodeProtocol").value,
        host: $("nodeHost").value.trim(),
        port: Number($("nodePort").value || 0),
        auth: $("nodeAuth").value,
        sni: $("nodeSni").value.trim(),
        insecure: $("nodeInsecure").checked,
        obfs: $("nodeObfs").value.trim(),
        obfs_password: $("nodeObfsPass").value,
        alpn: "",
        ws_path: $("nodeWsPath").value.trim(),
        cert_sha256: $("nodeCertSha256").value.trim(),
        source: "自建节点",
      };
      try {
        state.nodes = await invoke("upsert_node", { input });
        closeModal("manualModal");
        renderNodes();
        renderStatus();
        showToast("节点已保存", "ok");
      } catch (e) {
        showToast(String(e), "err");
      }
    });

    // Table actions
    $("nodeTableBody").addEventListener("click", async (ev) => {
      const connBtn = ev.target.closest("[data-connect-id]");
      if (connBtn) {
        const id = connBtn.dataset.connectId;
        try {
          if (state.status.connected && state.status.active_node_id === id) {
            state.status = await invoke("disconnect_node");
            showToast("已断开连接", "ok");
          } else {
            state.status.connecting = true;
            renderStatus();
            state.status = await invoke("connect_node", { nodeId: id });
            showToast(`已连接 ${state.status.active_node_name || ""}`, "ok");
          }
          renderStatus();
          renderNodes();
        } catch (e) {
          state.status.connecting = false;
          renderStatus();
          showToast(String(e), "err");
        }
        return;
      }

      const editBtn = ev.target.closest("[data-edit-id]");
      if (editBtn) {
        const node = state.nodes.find((n) => n.id === editBtn.dataset.editId);
        if (node) openManualModal(node);
        return;
      }

      const delBtn = ev.target.closest("[data-del-id]");
      if (delBtn) {
        const id = delBtn.dataset.delId;
        const node = state.nodes.find((n) => n.id === id);
        if (!window.confirm(`确定删除节点「${node ? node.name : id}」？`)) return;
        try {
          state.nodes = await invoke("delete_node", { nodeId: id });
          renderNodes();
          renderStatus();
          showToast("节点已删除", "ok");
        } catch (e) {
          showToast(String(e), "err");
        }
      }
    });

    $("probeAllBtn").addEventListener("click", async () => {
      const btn = $("probeAllBtn");
      btn.disabled = true;
      btn.textContent = "探测中...";
      try {
        state.nodes = await invoke("probe_all_nodes");
        renderNodes();
        showToast("节点延迟探测完成", "ok");
      } catch (e) {
        showToast(String(e), "err");
      } finally {
        btn.disabled = false;
        btn.textContent = "批量测延迟";
      }
    });

    $("exportNodesBtn").addEventListener("click", async () => {
      const json = JSON.stringify(state.nodes, null, 2);
      try {
        await navigator.clipboard.writeText(json);
        showToast(`已复制 ${state.nodes.length} 个节点的 JSON 配置到剪贴板`, "ok");
      } catch {
        const blob = new Blob([json], { type: "application/json" });
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = "miyalink-nodes.json";
        a.click();
        URL.revokeObjectURL(url);
      }
    });

    // Speedtest & Split test
    $("runSplitTestBtn").addEventListener("click", async () => {
      const btn = $("runSplitTestBtn");
      btn.disabled = true;
      btn.textContent = "检测中...";
      try {
        const res = await invoke("test_split_routing");
        $("splitDomStatus").textContent = res.domestic.ok ? "直连正常" : "异常";
        $("splitDomStatus").className = `pill-chip mono ${res.domestic.ok ? "sage" : "warn"}`;
        $("splitDomLatency").textContent = res.domestic.latency_ms != null ? `${res.domestic.latency_ms} ms` : "-- ms";
        $("splitDomDetail").textContent = res.domestic.detail;

        $("splitGlbStatus").textContent = res.global.ok ? "代理正常" : "未通";
        $("splitGlbStatus").className = `pill-chip mono ${res.global.ok ? "sage" : "warn"}`;
        $("splitGlbLatency").textContent = res.global.latency_ms != null ? `${res.global.latency_ms} ms` : "-- ms";
        $("splitGlbDetail").textContent = res.global.detail;
      } catch (e) {
        showToast(String(e), "err");
      } finally {
        btn.disabled = false;
        btn.textContent = "检测分流";
      }
    });

    $("runSpeedtestBtn").addEventListener("click", async () => {
      const btn = $("runSpeedtestBtn");
      btn.disabled = true;
      btn.textContent = "测速中...";
      $("speedStage").textContent = "正在探测全部节点延迟...";
      try {
        try {
          state.nodes = await invoke("probe_all_nodes");
          renderNodes();
        } catch (probeErr) {
          showToast(`节点延迟探测失败: ${probeErr}`, "err");
        }
        $("speedStage").textContent = "正在测量 Ping 与抖动...";
        const res = await invoke("start_speedtest");
        $("stPing").textContent = res.ping_ms != null ? `${res.ping_ms} ms` : "-- ms";
        $("stJitter").textContent = res.jitter_ms != null ? `${res.jitter_ms} ms` : "-- ms";
        $("stDown").textContent = res.download_mbps != null ? `${res.download_mbps} Mbps` : "-- Mbps";
        $("stUp").textContent = res.upload_mbps != null ? `${res.upload_mbps} Mbps` : "-- Mbps";
        $("speedBigNum").textContent = res.download_mbps != null ? Number(res.download_mbps).toFixed(1) : "0.0";
        $("speedNote").textContent = res.note;
        $("speedStage").textContent = "测速完成";
        renderNodes();
      } catch (e) {
        $("speedStage").textContent = "测速失败";
        showToast(String(e), "err");
      } finally {
        btn.disabled = false;
        btn.textContent = "开始全链路测速";
      }
    });

    // Settings & Logs
    $("saveSettingsBtn").addEventListener("click", async () => {
      const next = {
        ...state.settings,
        listen_port: Number($("setListenPort").value || 7749),
        auto_sysproxy: $("setAutoSysproxy").checked,
        allow_lan: $("setAllowLan").checked,
        hysteria_path: $("setHy2Path").value.trim(),
      };
      try {
        state.settings = await invoke("update_settings", { settings: next });
        renderSettings();
        showToast("设置已保存", "ok");
      } catch (e) {
        showToast(String(e), "err");
      }
    });

    $("downloadHy2Btn").addEventListener("click", (e) => handleDownloadHy2(e.currentTarget));
    $("bannerDownloadHy2Btn").addEventListener("click", (e) => handleDownloadHy2(e.currentTarget));

    $("checkUpdateBtn").addEventListener("click", async () => {
      const btn = $("checkUpdateBtn");
      btn.disabled = true;
      await checkUpdatesSilent(true);
      btn.disabled = false;
    });

    $("copyLogsBtn").addEventListener("click", async () => {
      const text = state.logs.map((l) => `${l.timestamp} [${l.level}] ${l.message}`).join("\n");
      try {
        await navigator.clipboard.writeText(text);
        showToast("日志已复制到剪贴板", "ok");
      } catch {
        showToast("复制失败", "err");
      }
    });

    $("clearLogsBtn").addEventListener("click", async () => {
      try {
        await invoke("clear_logs");
        state.logs = [];
        renderLogs();
      } catch (e) {
        showToast(String(e), "err");
      }
    });
  }

  async function init() {
    try {
      const savedTheme = localStorage.getItem("miyalink_theme");
      if (savedTheme === "dark" || savedTheme === "light") {
        applyTheme(savedTheme);
      } else if (window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches) {
        applyTheme("dark");
      } else {
        applyTheme("light");
      }
    } catch {
      applyTheme("light");
    }
    bindEvents();
    if (hasTauri) {
      try {
        const snap = await invoke("get_snapshot");
        state.status = snap.status;
        state.settings = snap.settings;
        state.nodes = snap.nodes || [];
        state.logs = snap.logs || [];
      } catch (e) {
        showToast(`初始化失败: ${e}`, "err");
      }

      await listen("miyalink:status", (ev) => {
        state.status = ev.payload;
        renderStatus();
        renderNodes();
      });

      await listen("miyalink:log", (ev) => {
        state.logs.push(ev.payload);
        if (state.logs.length > 300) state.logs.shift();
        renderLogs();
      });

      await listen("miyalink:speedtest-progress", (ev) => {
        const p = ev.payload;
        $("speedStage").textContent = p.stage || "";
        $("speedBigNum").textContent = Number(p.current_mbps || 0).toFixed(1);
        if (p.ping_ms != null) $("stPing").textContent = `${p.ping_ms} ms`;
        if (p.jitter_ms != null) $("stJitter").textContent = `${p.jitter_ms} ms`;
        if (p.download_mbps != null) $("stDown").textContent = `${p.download_mbps} Mbps`;
        if (p.upload_mbps != null) $("stUp").textContent = `${p.upload_mbps} Mbps`;
      });

      setTimeout(() => checkUpdatesSilent(false), 1800);
    }

    renderStatus();
    renderNodes();
    renderSettings();
    renderLogs();
  }

  init();
})();
