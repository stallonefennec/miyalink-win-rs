(() => {
  const hasTauri = Boolean(window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke);

  async function invoke(cmd, args = {}) {
    if (!hasTauri) {
      throw new Error("当前为浏览器静态预览模式，需在 MiyaLink.exe 桌面端运行");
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
      version: "0.5.2",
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
    pendingUpdate: null,
    connectError: false,
  };

  const $ = (id) => document.getElementById(id);

  let toastTimer = null;
  function showToast(msg, type = "ok") {
    const el = $("toast");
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
    const map = { hysteria2: "Hysteria2", socks5: "SOCKS5", http: "HTTP", miyawire: "MiyaWire" };
    return map[p] || p || "--";
  }

  function escHtml(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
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
    if (tab === "billing") {
      refreshBridgeStatus();
    }
  }

  function renderStatus() {
    const st = state.status;
    $("sidebarVersion").textContent = `Windows · v${st.version || "0.5.0"}`;
    $("aboutVersion").textContent = `v${st.version || "0.5.0"}`;
    $("sidebarListenAddr").textContent = st.listen_addr || "127.0.0.1:7749";
    $("heroListenAddr").textContent = st.listen_addr || "127.0.0.1:7749";
    $("sidebarHy2State").textContent = st.hysteria_ready ? "已就绪" : "未安装";
    $("settingsHy2Status").textContent = st.hysteria_ready ? "已就绪" : "未找到";
    $("settingsHy2Path").textContent = st.hysteria_path || "未检测到 hysteria.exe";

    const dotClass = st.connected ? "dot connected" : st.connecting ? "dot connecting" : "dot";
    $("sidebarDot").className = dotClass;
    $("heroDot").className = dotClass;

    const statusLabel = st.connected ? "已连接" : st.connecting ? "连接中..." : "未连接";
    $("sidebarStatusText").textContent = statusLabel;
    $("heroStateText").textContent = statusLabel;
    $("heroStateText").className = `hero-state${st.connected ? " connected" : ""}`;

    const pBtn = $("powerBtn");
    pBtn.disabled = st.connecting;
    const ringState = st.connected ? "connected" : st.connecting ? "connecting" : state.connectError ? "error" : "idle";
    $("ringWrap").dataset.s = ringState;
    $("ringTxt").textContent = st.connected
      ? fmtUptime(st.uptime_secs)
      : st.connecting
        ? "连接中…"
        : state.connectError
          ? "重试连接"
          : "点击连接";

    $("heroNodeName").textContent = st.active_node_name || "尚未选择节点";
    $("heroProtoTag").textContent = st.active_node_protocol || "--";
    $("heroNodeMeta").textContent = st.active_node_host
      ? `${st.active_node_host}${st.connected ? " · 隧道运行中" : " · 点击左侧电源按钮连接"}`
      : "请先在「节点与云主机」导入或添加节点";

    const sysChip = $("sysproxyChip");
    sysChip.textContent = st.sysproxy_active ? "系统代理：已接管" : "系统代理：未启用";
    sysChip.className = `chip${st.sysproxy_active ? " ok" : ""}`;

    $("uptimeChip").textContent = fmtUptime(st.uptime_secs);
    $("metricRxBps").textContent = fmtBps(st.rx_bps);
    $("metricTxBps").textContent = fmtBps(st.tx_bps);
    $("metricRxTotal").textContent = `累计 ${fmtBytes(st.rx_total)}`;
    $("metricTxTotal").textContent = `累计 ${fmtBytes(st.tx_total)}`;
    $("metricLatency").textContent = st.last_latency_ms != null ? `${st.last_latency_ms} ms` : "-- ms";
    $("billingSessionTraffic").textContent = fmtBytes((st.tx_total || 0) + (st.rx_total || 0));

    const isSmart = st.routing_mode !== "global";
    $("metricModeVal").textContent = isSmart ? "智能分流" : "全局代理";
    $("metricModeSub").textContent = isSmart ? "国内直连 · 海外代理" : "全部流量走代理隧道";
    document.querySelectorAll("#routingSegmented .seg-btn").forEach((b) => {
      b.classList.toggle("active", b.dataset.mode === (isSmart ? "smart" : "global"));
    });

    const hasHy2Node = state.nodes.some((n) => n.protocol === "hysteria2");
    $("hy2WarnBanner").classList.toggle("hidden", !hasHy2Node || st.hysteria_ready);
  }

  function renderNodes() {
    const nodes = state.nodes;
    const activeId = state.status.active_node_id || state.settings.active_node_id;
    const connected = state.status.connected;

    $("navNodeCount").textContent = String(nodes.length);
    $("billingNodeCount").textContent = String(nodes.length);

    // Quick node switcher on Overview
    const qList = $("quickNodeList");
    if (!nodes.length) {
      qList.innerHTML = `<div class="muted" style="grid-column:1/-1;padding:10px 2px;">当前还没有节点，点击右上角「导入节点」粘贴 hy2:// / socks5:// / http:// 链接即可立即使用。</div>`;
    } else {
      qList.innerHTML = nodes.slice(0, 6).map((n) => {
        const isSel = n.id === activeId;
        const isConn = isSel && connected;
        const lat = n.latency_ms != null ? `${n.latency_ms} ms` : "--";
        return `
          <div class="quick-node${isSel ? " selected" : ""}${isConn ? " connected" : ""}" data-select-id="${escHtml(n.id)}">
            <div class="qn-left">
              <span class="dot${isConn ? " connected" : ""}"></span>
              <div style="min-width:0;">
                <div class="qn-name">${escHtml(n.name)}</div>
                <div class="qn-sub mono">${escHtml(protoLabel(n.protocol))} · ${escHtml(n.host)}:${n.port}</div>
              </div>
            </div>
            <span class="mono muted">${escHtml(lat)}</span>
          </div>`;
      }).join("");
    }

    // Full table on Nodes page
    const tbody = $("nodeTableBody");
    const empty = $("nodeEmptyState");
    if (!nodes.length) {
      tbody.innerHTML = "";
      empty.classList.remove("hidden");
    } else {
      empty.classList.add("hidden");
      tbody.innerHTML = nodes.map((n) => {
        const isSel = n.id === activeId;
        const isConn = isSel && connected;
        const lat = n.latency_ms != null ? `${n.latency_ms} ms` : "--";
        return `
          <tr>
            <td>
              <div class="node-cell-name">
                <span class="dot${isConn ? " connected" : ""}"></span>
                <span>${escHtml(n.name)}</span>
              </div>
            </td>
            <td><span class="tag mono">${escHtml(protoLabel(n.protocol))}</span></td>
            <td class="mono">${escHtml(n.host)}:${n.port}</td>
            <td class="muted">${escHtml(n.source || "自建节点")}</td>
            <td class="mono">${escHtml(lat)}</td>
            <td class="text-right">
              <div class="btn-row" style="justify-content:flex-end;">
                <button class="btn ${isConn ? "btn-secondary" : "btn-primary"} btn-sm" data-connect-id="${escHtml(n.id)}">${isConn ? "断开" : "连接"}</button>
                <button class="btn btn-ghost btn-sm" data-edit-id="${escHtml(n.id)}">编辑</button>
                <button class="btn btn-danger-ghost btn-sm" data-del-id="${escHtml(n.id)}">删除</button>
              </div>
            </td>
          </tr>`;
      }).join("");
    }

    const hasHy2Node = nodes.some((n) => n.protocol === "hysteria2");
    $("hy2WarnBanner").classList.toggle("hidden", !hasHy2Node || state.status.hysteria_ready);
  }

  function renderSettings() {
    const s = state.settings;
    $("setListenPort").value = s.listen_port || 7749;
    $("setBridgeEndpoint").value = s.bridge_endpoint || "http://127.0.0.1:18920";
    $("setAutoSysproxy").checked = Boolean(s.auto_sysproxy);
    $("setAllowLan").checked = Boolean(s.allow_lan);
    $("setHy2Path").value = s.hysteria_path || "";
    $("bridgeEndpointText").textContent = s.bridge_endpoint || "http://127.0.0.1:18920";
  }

  function renderLogs() {
    const box = $("logContainer");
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

  function openManualModal(node = null) {
    $("manualModalTitle").textContent = node ? "编辑节点" : "手动添加节点";
    $("nodeEditId").value = node ? node.id : "";
    $("nodeName").value = node ? node.name : "";
    $("nodeProtocol").value = node ? node.protocol : "hysteria2";
    $("nodeHost").value = node ? node.host : "";
    $("nodePort").value = node ? node.port : 443;
    $("nodeAuth").value = node ? node.auth : "";
    $("nodeSni").value = node ? node.sni : "";
    $("nodeObfs").value = node ? node.obfs : "";
    $("nodeObfsPass").value = node ? node.obfs_password : "";
    $("nodeInsecure").checked = node ? Boolean(node.insecure) : false;
    toggleHy2Fields();
    openModal("manualModal");
  }

  function toggleHy2Fields() {
    const isHy2 = $("nodeProtocol").value === "hysteria2";
    $("hy2ExtraFields").classList.toggle("hidden", !isHy2);
  }

  async function refreshBridgeStatus() {
    try {
      const res = await invoke("check_bridge_status");
      $("bridgeEndpointText").textContent = res.endpoint;
      const chip = $("bridgeStateChip");
      chip.textContent = res.connected ? "已连接" : "未运行";
      chip.className = `chip${res.connected ? " ok" : ""}`;
      $("bridgeDetailText").textContent = res.detail;
    } catch (e) {
      $("bridgeDetailText").textContent = String(e);
    }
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
    $("copyListenBtn").addEventListener("click", async () => {
      const addr = state.status.listen_addr || "127.0.0.1:7749";
      try {
        await navigator.clipboard.writeText(`http://${addr}`);
        showToast(`已复制 http://${addr}`, "ok");
      } catch {
        showToast(`代理地址: http://${addr}`, "ok");
      }
    });

    // Quick speedtest shortcuts on Overview
    $("quickSpeedtestBtn").addEventListener("click", () => switchTab("speedtest"));
    $("metricLatencyCard").addEventListener("click", () => switchTab("speedtest"));

    // Red "Restart to Update" button on Overview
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
    $("quickImportBtn").addEventListener("click", () => {
      $("importTextarea").value = "";
      $("importFeedback").classList.add("hidden");
      openModal("importModal");
    });
    $("quickGoNodesBtn").addEventListener("click", () => switchTab("nodes"));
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

    // Nodes page actions
    const openImp = () => {
      $("importTextarea").value = "";
      $("importFeedback").classList.add("hidden");
      openModal("importModal");
    };
    $("openImportModalBtn").addEventListener("click", openImp);
    $("emptyImportBtn").addEventListener("click", openImp);
    $("openManualModalBtn").addEventListener("click", () => openManualModal(null));
    $("emptyManualBtn").addEventListener("click", () => openManualModal(null));
    $("nodeProtocol").addEventListener("change", toggleHy2Fields);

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

    $("nodeTableBody").addEventListener("click", async (ev) => {
      const connBtn = ev.target.closest("[data-connect-id]");
      if (connBtn) {
        const id = connBtn.dataset.connectId;
        try {
          if (state.status.connected && state.status.active_node_id === id) {
            state.status = await invoke("disconnect_node");
            showToast("已断开连接", "ok");
          } else {
            state.status = await invoke("connect_node", { nodeId: id });
            showToast(`已连接 ${state.status.active_node_name || ""}`, "ok");
          }
          renderStatus();
          renderNodes();
        } catch (e) {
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
        showToast("节点 TCP 延迟探测完成", "ok");
      } catch (e) {
        showToast(String(e), "err");
      } finally {
        btn.disabled = false;
        btn.textContent = "测延迟";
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
        $("splitDomStatus").className = `chip mono${res.domestic.ok ? " ok" : " warn"}`;
        $("splitDomLatency").textContent = res.domestic.latency_ms != null ? `${res.domestic.latency_ms} ms` : "-- ms";
        $("splitDomDetail").textContent = res.domestic.detail;

        $("splitGlbStatus").textContent = res.global.ok ? "代理正常" : "未通";
        $("splitGlbStatus").className = `chip mono${res.global.ok ? " ok" : " warn"}`;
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
      $("speedStage").textContent = "正在测量 Ping 与抖动...";
      try {
        const res = await invoke("start_speedtest");
        $("stPing").textContent = res.ping_ms != null ? `${res.ping_ms} ms` : "-- ms";
        $("stJitter").textContent = res.jitter_ms != null ? `${res.jitter_ms} ms` : "-- ms";
        $("stDown").textContent = res.download_mbps != null ? `${res.download_mbps} Mbps` : "-- Mbps";
        $("stUp").textContent = res.upload_mbps != null ? `${res.upload_mbps} Mbps` : "-- Mbps";
        $("speedBigNum").textContent = res.download_mbps != null ? String(res.download_mbps) : "0.0";
        $("speedNote").textContent = res.note;
      } catch (e) {
        showToast(String(e), "err");
      } finally {
        btn.disabled = false;
        btn.textContent = "开始隧道测速";
      }
    });

    // Billing / Bridge
    $("refreshBridgeBtn").addEventListener("click", refreshBridgeStatus);

    // Settings & Logs
    $("saveSettingsBtn").addEventListener("click", async () => {
      const next = {
        ...state.settings,
        listen_port: Number($("setListenPort").value || 7749),
        bridge_endpoint: $("setBridgeEndpoint").value.trim(),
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

      // Silent auto-check for updates on startup
      setTimeout(() => checkUpdatesSilent(false), 1800);
    }

    renderStatus();
    renderNodes();
    renderSettings();
    renderLogs();
  }

  init();
})();
