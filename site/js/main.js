// VxpEmu site interactions: i18n toggle, reveal, counters, and the two
// gallery rows (VRE .axf and MRE .vxp). Curated from docs/Game-Compatibility.md.

(function () {
  "use strict";

  var DOCS = "https://raw.githubusercontent.com/AloysHF/VxpEmu/master/docs/";
  var HERO = "images/%E6%89%91%E9%B1%BC%E8%BE%BE%E4%BA%BA_240x320_SC.png";

  function imageUrl(path) {
    return DOCS + path;
  }

  // Each entry matches one verified row in the compatibility document.
  var AXF = [
    { zh: "美少女炫彩方块", en: "Blocks 1231qv", img: "images/Blocks1231qv.png", status: "Playable",
      dzh: "已实际进入棋盘，脚本按键可左右移动方块；桌面与 RetroArch 均已验证。",
      den: "Board reached; scripted keys move the piece. Verified on desktop and RetroArch." },
    { zh: "VRE 图形应用", en: "differ0116qv", img: "images/differ0116qv.png", status: "Captured",
      dzh: "VRE 启动画面，捕获帧含 124 种颜色。", den: "VRE startup capture with 124 colors." },
    { zh: "翻翻乐", en: "Fanfanle QVGA", img: "images/fanfanleQVGA%E3%80%90%E7%BF%BB%E7%BF%BB%E4%B9%90%E3%80%91.png", status: "Captured",
      dzh: "休闲配对游戏画面，捕获帧含 323 种颜色。", den: "Matching-game capture with 323 colors." },
    { zh: "环岛浮生记", en: "Life on the Island", img: "images/life1022qv%E3%80%90%E7%8E%AF%E5%B2%9B%E6%B5%AE%E7%94%9F%E8%AE%B0%E3%80%91.png", status: "Captured",
      dzh: "此前黑屏，现已恢复插图标题与菜单。", den: "Previously black; illustrated title and menu recovered." },
    { zh: "VRE 图形应用", en: "mhbsV15qv-d", img: "images/mhbsV15qv-d.png", status: "Captured",
      dzh: "VRE 启动画面，捕获帧含 281 种颜色。", den: "VRE startup capture with 281 colors." },
    { zh: "推箱子", en: "Push Box", img: "images/pushBox0819%E3%80%90%E6%8E%A8%E7%AE%B1%E5%AD%90%E3%80%91.png", status: "Captured",
      dzh: "推箱子关卡画面，捕获帧含 258 种颜色。", den: "Sokoban board capture with 258 colors." },
    { zh: "墙中公主", en: "Princess in the Wall", img: "images/qzgz1219qv%E3%80%90%E5%A2%99%E4%B8%AD%E5%85%AC%E4%B8%BB%E3%80%91.png", status: "Captured",
      dzh: "六键输入后的画面，捕获帧含 351 种颜色。", den: "Capture after scripted keys, with 351 colors." },
    { zh: "俄罗斯方块", en: "Russian", img: "images/Russian.png", status: "Captured",
      dzh: "此前黑屏，现已恢复标题与菜单。", den: "Previously black; title and menu recovered." },
    { zh: "开心数独", en: "Happy Sudoku", img: "images/sudu0801qv%E3%80%90%E5%BC%80%E5%BF%83%E6%95%B0%E7%8B%AC%E3%80%91.png", status: "Captured",
      dzh: "六键输入后的数独画面，捕获帧含 130 种颜色。", den: "Sudoku capture after scripted keys, with 130 colors." },
    { zh: "超级玛丽", en: "Supermary QV", img: "images/supermary-qv.png", status: "Captured",
      dzh: "横版跳跃游戏标题画面，捕获帧含 191 种颜色。", den: "Platformer title capture with 191 colors." },
    { zh: "坦克大战", en: "Tank 0210qv", img: "images/Tank0210qv.png", status: "Captured",
      dzh: "坦克射击画面，捕获帧含 264 种颜色。", den: "Tank shooter capture with 264 colors." },
    { zh: "VRE 图形应用", en: "trave103qv", img: "images/trave103qv.png", status: "Captured",
      dzh: "高色彩启动画面，捕获帧含 1150 种颜色。", den: "High-color startup capture with 1150 colors." }
  ];

  var VXP = [
    { zh: "贪吃蛇 v1.0.5", en: "Snake v1.0.5", img: "images/%E8%B4%AA%E5%90%83%E8%9B%87%20v1.0.5.png", status: "Boots",
      dzh: "进入中文游戏菜单；玩法仍未验证。", den: "Reaches the Chinese game menu; gameplay unverified." },
    { zh: "MTK 直升机", en: "MTK Helicopter", img: "images/MTK%E7%9B%B4%E5%8D%87%E6%9C%BA_176220.png", status: "Playable",
      dzh: "关卡滚动、计分推进，确认键可操控直升机。", den: "Course scrolls, score advances, confirm key steers the helicopter." },
    { zh: "拳皇 2010", en: "King of Fighters 2010", img: "images/%E6%8B%B3%E7%9A%872010.png", status: "Captured",
      dzh: "此前黑屏，现已恢复对战场景、状态栏与屏幕按键。", den: "Previously black; arena, status bars, and on-screen controls recovered." },
    { zh: "三国关羽传", en: "Chronicle of Guan Yu", img: "images/%E4%B8%89%E5%9B%BD%E5%85%B3%E7%BE%BD%E4%BC%A0_v1.01.png", status: "Captured",
      dzh: "此前黑屏，现已恢复插图标题与开始提示。", den: "Previously black; illustrated title and start prompt recovered." },
    { zh: "愤怒的小鸟", en: "Angry Birds", img: "images/%E6%84%A4%E6%80%92%E7%9A%84%E5%B0%8F%E9%B8%9F_240x320_SC.png", status: "Captured",
      dzh: "标题画面与开始按钮。", den: "Game title and start button." },
    { zh: "扑鱼达人", en: "Fishing Master", img: "images/%E6%89%91%E9%B1%BC%E8%BE%BE%E4%BA%BA_240x320_SC.png", status: "Captured",
      dzh: "海底场景、炮台与 HUD，由按键和触控脚本进入。", den: "Underwater playfield, cannon, and HUD reached with scripted input." },
    { zh: "水果忍者", en: "Fruit Ninja", img: "images/%E6%B0%B4%E6%9E%9C%E5%BF%8D%E8%80%85_240x320_SC.png", status: "Captured",
      dzh: "模式选择界面。", den: "Mode-selection screen." },
    { zh: "超人 Superman", en: "Superman", img: "images/%E8%B6%85%E4%BA%BA%20Superman%20240x320.png", status: "Captured",
      dzh: "此前黑屏，现已恢复超人形象与滚动场景。", den: "Previously black; Superman art and scrolling scene recovered." },
    { zh: "复仇者 Avengers", en: "Avengers", img: "images/%E5%A4%8D%E4%BB%87%E8%80%85%20Avengers%20240x320.png", status: "Captured",
      dzh: "此前黑屏，现已恢复插图版游戏 Logo。", den: "Previously black; illustrated game logo recovered." },
    { zh: "极品飞车", en: "Need for Speed", img: "images/%E6%9E%81%E5%93%81%E9%A3%9E%E8%BD%A6%20Need%20For%20Speed%20240x320.png", status: "Captured",
      dzh: "赛道、赛车与圈数 HUD 的比赛画面。", den: "Race in progress with course, car, and lap HUD." },
    { zh: "N.O.V.A.3", en: "N.O.V.A.3", img: "images/N.O.V.A.3%20240x320.png", status: "Captured",
      dzh: "进入语言选择界面。", den: "Reaches the language-selection screen." },
    { zh: "武林 OL 2.0", en: "Wulin OL 2.0", img: "images/%E6%AD%A6%E6%9E%97OL2.0.png", status: "Title screen",
      dzh: "此前黑屏，现已恢复插图标题；联网玩法未验证。", den: "Previously black; illustrated title recovered. Online play unverified." }
  ];

  var STATUS = {
    "Playable": { zh: "可玩", en: "Playable", cls: "playable" },
    "Boots": { zh: "可启动", en: "Boots", cls: "boots" },
    "Captured": { zh: "已捕获", en: "Captured", cls: "" },
    "Title screen": { zh: "标题画面", en: "Title screen", cls: "" }
  };

  var I18N = {
    "nav.about": { zh: "平台简介", en: "About" },
    "nav.features": { zh: "核心特性", en: "Features" },
    "nav.gallery": { zh: "游戏画廊", en: "Gallery" },
    "nav.arch": { zh: "技术架构", en: "Architecture" },
    "nav.quickstart": { zh: "快速开始", en: "Quick Start" },
    "nav.play": { zh: "在线试玩", en: "Play Online" },
    "hero.title": {
      zh: "让功能机上的游戏<br><span class=\"accent\">重新亮起屏幕</span>",
      en: "Bring feature-phone games<br><span class=\"accent\">back to life</span>"
    },
    "hero.lead": {
      zh: "VxpEmu 用 Rust 真实执行 <code>.axf</code> 与 <code>.vxp</code> 中的 ARM/Thumb 代码并桥接 <code>vm_</code> 服务。同一套核心驱动桌面窗口、RetroArch 核心与浏览器核心。",
      en: "VxpEmu runs the ARM/Thumb code inside <code>.axf</code> and <code>.vxp</code> packages for real and bridges the <code>vm_</code> services. One core drives the desktop window, RetroArch, and the browser."
    },
    "hero.play": { zh: "▶ 在线试玩", en: "▶ Play Online" },
    "hero.download": { zh: "下载 Release", en: "Download Release" },
    "hero.source": { zh: "查看源码 ↗", en: "View Source ↗" },
    "hero.panel": { zh: "捕获帧 · 240×320 RGB565", en: "CAPTURE · 240×320 RGB565" },
    "about.title": { zh: "什么是 VRE / MRE？", en: "What are VRE / MRE?" },
    "about.p1": {
      zh: "VRE 与 MRE 是功能机上的应用运行时。应用以 <strong>.axf</strong> ELF 或 <strong>.vxp</strong> 包分发，内含位置无关的 ARM 机器码、资源与 UCS-2 文本，启动时通过 <code>vm_get_sym_entry</code> 解析平台 API。两代平台共享不少设计，但容器与启动约定不同；支持范围以兼容性记录为准。",
      en: "VRE and MRE are application runtimes on feature phones. Apps ship as <strong>.axf</strong> ELF images or <strong>.vxp</strong> packages with position-independent ARM code, resources, and UCS-2 text, resolving platform APIs through <code>vm_get_sym_entry</code> at load time. The two generations share much of their design but differ in containers and boot conventions; support follows the compatibility records."
    },
    "about.vre": { zh: "沃勤 VRE", en: "Vogins VRE" },
    "about.mre": { zh: "联发科 MRE", en: "MediaTek MRE" },
    "about.emuSub": { zh: "Rust 解释器", en: "Rust interpreter" },
    "stats.captures": { zh: "已记录包体", en: "Packages Documented" },
    "stats.capturesSub": { zh: "29 AXF + 303 VXP", en: "29 AXF + 303 VXP" },
    "stats.screens": { zh: "兼容性截图", en: "Compatibility Captures" },
    "stats.screensSub": { zh: "逐包复现与像素测量", en: "Reproduced and measured per package" },
    "stats.platforms": { zh: "应用平台", en: "Platforms" },
    "stats.platformsSub": { zh: "VRE · MRE", en: "VRE · MRE" },
    "stats.frontends": { zh: "运行前端", en: "Frontends" },
    "stats.frontendsSub": { zh: "桌面 · RetroArch · 浏览器", en: "Desktop · RetroArch · Browser" },
    "play.badge": { zh: "无需安装 · 浏览器直接运行", en: "No install · runs in your browser" },
    "play.title": { zh: "在线试玩 VRE / MRE 应用", en: "Play VRE / MRE Apps Online" },
    "play.desc": {
      zh: "选择本机的 .vxp 或 .axf 文件，即可在浏览器中运行。文件以 blob URL 加载，不会上传到服务器。",
      en: "Pick a .vxp or .axf file from your device and run it in the browser. The file is loaded through a blob URL and is never uploaded."
    },
    "play.button": { zh: "▶ 开始试玩", en: "▶ Start Playing" },
    "features.title": { zh: "核心特性", en: "Core Features" },
    "features.sub": { zh: "解释执行真实客机代码，而不是播放资源预览", en: "Real guest execution, not a resource preview" },
    "features.cpu": { zh: "ARM / Thumb 解释器", en: "ARM / Thumb Interpreter" },
    "features.cpuDesc": {
      zh: "纯 Rust 的 ARMv5TE 与 Thumb 解释执行，含 interworking 分支、块传输与类型化停机。",
      en: "Pure-Rust ARMv5TE and Thumb execution with interworking branches, block transfers, and typed halts."
    },
    "features.bridge": { zh: "vm_ 服务桥", en: "vm_ Service Bridge" },
    "features.bridgeDesc": {
      zh: "按符号解析平台调用，桥接屏幕、输入、文件、内存、定时器、文本与图形服务。",
      en: "Symbol-resolved platform calls for display, input, files, memory, timers, text, and graphics."
    },
    "features.loader": { zh: "双代包加载器", en: "Two Generations of Packages" },
    "features.loaderDesc": {
      zh: "读取 VRE .axf ELF 与 MRE .vxp 标签块，直接从 zlib 或 LZMA1 流重建压缩镜像。",
      en: "Reads VRE .axf ELF images and MRE .vxp tag blocks, rebuilding compressed images from zlib or LZMA1 streams."
    },
    "features.display": { zh: "RGB565 显示与输入", en: "RGB565 Display and Input" },
    "features.displayDesc": {
      zh: "图层合成、透明与平铺位图、画布旋转，以及按键与触控事件的确定性投送。",
      en: "Layer composition, transparent and tiled blits, canvas rotation, and deterministic key and pen events."
    },
    "features.state": { zh: "存档与确定性截图", en: "Save States and Captures" },
    "features.stateDesc": {
      zh: "内容绑定的校验和存档、客机文件持久化，以及无头逐帧运行与 PNG 捕获。",
      en: "Content-bound checksummed save states, guest file persistence, and headless frame stepping with PNG capture."
    },
    "features.frontend": { zh: "三处共用同一核心", en: "One Core, Three Frontends" },
    "features.frontendDesc": {
      zh: "桌面窗口、libretro 核心与 EmulatorJS 浏览器核心共享平台无关的模拟逻辑。",
      en: "The desktop window, libretro core, and EmulatorJS browser core share the same platform-independent logic."
    },
    "gallery.title": { zh: "游戏画廊", en: "Game Gallery" },
    "gallery.sub": {
      zh: "AXF 与 VXP 各一行 · 精选自逐包验证的兼容性截图",
      en: "One row for AXF, one for VXP · selected from verified compatibility captures"
    },
    "gallery.axf": { zh: "VRE / AXF", en: "VRE / AXF" },
    "gallery.vxp": { zh: "MRE / VXP", en: "MRE / VXP" },
    "gallery.axfNote": {
      zh: "VRE 1.x · ELF 包 · 12 个精选画面",
      en: "VRE 1.x · ELF packages · 12 selected captures"
    },
    "gallery.vxpNote": {
      zh: "MRE 应用 · 标签块包 · 12 个精选画面",
      en: "MRE applications · tagged packages · 12 selected captures"
    },
    "gallery.more": {
      zh: "完整列表与复现步骤见 Game Compatibility 文档 ↗",
      en: "See the Game Compatibility document for the full list and reproduction steps ↗"
    },
    "arch.title": { zh: "技术架构", en: "Architecture" },
    "arch.sub": { zh: "平台无关核心，前端只负责窗口、输入与交付", en: "Platform-independent core; frontends handle windows, input, and delivery" },
    "arch.frontends": { zh: "前端", en: "Frontends" },
    "arch.standalone": { zh: "桌面窗口 · minifb", en: "Desktop window · minifb" },
    "arch.libretro": { zh: "RetroArch · cdylib", en: "RetroArch · cdylib" },
    "arch.browser": { zh: "浏览器 · WASM", en: "Browser · WASM" },
    "arch.core": { zh: "核心引擎", en: "Core Engine" },
    "arch.platforms": { zh: "目标平台", en: "Platforms" },
    "qs.title": { zh: "快速开始", en: "Quick Start" },
    "qs.sub": { zh: "几行命令即可运行一个应用", en: "A few commands are enough to run an application" },
    "qs.standalone": { zh: "桌面运行", en: "Standalone" },
    "qs.s1": { zh: "从 Releases 下载对应平台二进制", en: "Download a binary from Releases" },
    "qs.s3": { zh: "方向键移动 · Enter 确认 · Z / X 软键 · 0–9 数字键", en: "Arrows move · Enter confirms · Z / X soft keys · 0–9 digits" },
    "qs.r1": { zh: "下载 libretro 核心并放入 cores/", en: "Download the libretro core into cores/" },
    "qs.r2Mid": { zh: "放入 info/", en: "into info/" },
    "qs.build": { zh: "从源码编译", en: "Build from Source" },
    "footer.desc": { zh: "用 Rust 编写的 VRE / MRE 功能机应用模拟器", en: "A Rust emulator for VRE / MRE feature-phone applications" },
    "footer.project": { zh: "项目", en: "Project" },
    "footer.community": { zh: "社区", en: "Community" },
    "footer.docs": { zh: "文档", en: "Docs" },
    "footer.contrib": { zh: "贡献指南", en: "Contributing" },
    "footer.standalone": { zh: "独立模拟器", en: "Standalone Emulator" },
    "footer.retro": { zh: "RetroArch 核心", en: "RetroArch Core" },
    "footer.gamelist": { zh: "游戏兼容性", en: "Game Compatibility" },
    "footer.copy": { zh: "GPL-3.0-or-later © 2026 Aloys. Built with Rust.", en: "GPL-3.0-or-later © 2026 Aloys. Built with Rust." }
  };

  var languageKey = "vxpemu-site-lang";
  var currentLang;
  try {
    currentLang = localStorage.getItem(languageKey) || (navigator.language.toLowerCase().indexOf("zh") === 0 ? "zh" : "en");
  } catch (error) {
    currentLang = "zh";
  }

  function text(entry, lang) {
    return entry && entry[lang] ? entry[lang] : "";
  }

  function applyLang(lang) {
    currentLang = lang;
    document.documentElement.lang = lang === "zh" ? "zh-CN" : "en";
    var toggle = document.getElementById("lang-toggle");
    if (toggle) {
      toggle.textContent = lang === "zh" ? "EN" : "中文";
      toggle.setAttribute("aria-label", lang === "zh" ? "Switch to English" : "切换到中文");
    }
    document.querySelectorAll("[data-i18n]").forEach(function (node) {
      var value = text(I18N[node.getAttribute("data-i18n")], lang);
      if (value) node.innerHTML = value;
    });
    var hero = document.getElementById("hero-shot");
    if (hero) hero.alt = lang === "zh" ? "VxpEmu 运行 VXP 应用的实际画面" : "VxpEmu running a VXP application";
    buildGallery();
    try {
      localStorage.setItem(languageKey, lang);
    } catch (error) {
      // Language persistence is optional in restricted browsing contexts.
    }
  }

  function setupLangToggle() {
    var toggle = document.getElementById("lang-toggle");
    if (toggle) {
      toggle.addEventListener("click", function () {
        applyLang(currentLang === "zh" ? "en" : "zh");
      });
    }
  }

  function setupReveal() {
    var elements = document.querySelectorAll(".section-title, .section-sub, .feature-card, .qs-card, .stat, .arch-box");
    if (!("IntersectionObserver" in window)) return;
    elements.forEach(function (element) { element.classList.add("reveal"); });
    var observer = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (entry.isIntersecting) {
          entry.target.classList.add("visible");
          observer.unobserve(entry.target);
        }
      });
    }, { threshold: 0.12 });
    elements.forEach(function (element) { observer.observe(element); });
  }

  function setupCounters() {
    var nodes = document.querySelectorAll(".stat-num");
    function count(node) {
      var target = parseInt(node.getAttribute("data-count"), 10);
      var start = performance.now();
      var duration = 900;
      function tick(now) {
        var progress = Math.min((now - start) / duration, 1);
        var eased = 1 - Math.pow(1 - progress, 3);
        node.textContent = Math.round(target * eased);
        if (progress < 1) requestAnimationFrame(tick);
      }
      requestAnimationFrame(tick);
    }
    if (!("IntersectionObserver" in window)) {
      nodes.forEach(count);
      return;
    }
    var observer = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (entry.isIntersecting) {
          observer.unobserve(entry.target);
          count(entry.target);
        }
      });
    }, { threshold: 0.5 });
    nodes.forEach(function (node) { observer.observe(node); });
  }

  function buildCarousel(games) {
    var wrapper = document.createElement("div");
    wrapper.className = "carousel-wrapper";

    var prev = document.createElement("button");
    prev.type = "button";
    prev.className = "carousel-btn carousel-prev";
    prev.setAttribute("aria-label", currentLang === "zh" ? "上一页" : "Previous");
    prev.innerHTML = "&#8249;";

    var viewport = document.createElement("div");
    viewport.className = "carousel-viewport";
    var track = document.createElement("div");
    track.className = "carousel-track";

    games.forEach(function (game) {
      var figure = document.createElement("figure");
      figure.className = "gallery-item";

      var shot = document.createElement("div");
      shot.className = "shot";
      var img = document.createElement("img");
      img.loading = "lazy";
      img.src = imageUrl(game.img);
      img.alt = text({ zh: game.zh, en: game.en }, currentLang);
      shot.appendChild(img);

      var caption = document.createElement("figcaption");
      var name = document.createElement("strong");
      name.className = "name";
      name.textContent = text({ zh: game.zh, en: game.en }, currentLang);
      var pkg = document.createElement("span");
      pkg.className = "pkg";
      var fileName = game.img.split("/").pop().replace(/\.png$/, "");
      try {
        fileName = decodeURIComponent(fileName);
      } catch (error) {
        // Keep the encoded form when a screenshot name is not valid UTF-8.
      }
      pkg.textContent = fileName;
      var desc = document.createElement("span");
      desc.className = "desc";
      desc.textContent = currentLang === "zh" ? game.dzh : game.den;
      var status = STATUS[game.status] || { cls: "" };
      var pill = document.createElement("span");
      pill.className = "pill" + (status.cls ? " " + status.cls : "");
      pill.textContent = text(status, currentLang) || game.status;

      caption.appendChild(name);
      caption.appendChild(pkg);
      caption.appendChild(desc);
      caption.appendChild(pill);
      figure.appendChild(shot);
      figure.appendChild(caption);
      track.appendChild(figure);
    });

    viewport.appendChild(track);

    var next = document.createElement("button");
    next.type = "button";
    next.className = "carousel-btn carousel-next";
    next.setAttribute("aria-label", currentLang === "zh" ? "下一页" : "Next");
    next.innerHTML = "&#8250;";

    var dots = document.createElement("div");
    dots.className = "carousel-dots";

    wrapper.appendChild(prev);
    wrapper.appendChild(viewport);
    wrapper.appendChild(next);
    wrapper.appendChild(dots);
    initCarousel(wrapper);
    return wrapper;
  }

  function cardsPerView() {
    if (window.innerWidth > 1000) return 4;
    if (window.innerWidth > 600) return 2;
    return 1;
  }

  function initCarousel(wrapper) {
    var viewport = wrapper.querySelector(".carousel-viewport");
    var track = wrapper.querySelector(".carousel-track");
    var prev = wrapper.querySelector(".carousel-prev");
    var next = wrapper.querySelector(".carousel-next");
    var dots = wrapper.querySelector(".carousel-dots");
    var page = 0;

    function totalPages() {
      return Math.max(1, Math.ceil(track.children.length / cardsPerView()));
    }

    function goTo(target) {
      page = Math.max(0, Math.min(target, totalPages() - 1));
      var card = track.querySelector(".gallery-item");
      var gap = parseFloat(window.getComputedStyle(track).columnGap) || 0;
      var pageWidth = card ? cardsPerView() * (card.offsetWidth + gap) : viewport.clientWidth;
      var maxOffset = Math.max(0, track.scrollWidth - viewport.clientWidth);
      track.style.transform = "translateX(-" + Math.min(page * pageWidth, maxOffset) + "px)";
      dots.querySelectorAll(".carousel-dot").forEach(function (dot, index) {
        dot.classList.toggle("active", index === page);
      });
    }

    function renderDots() {
      dots.innerHTML = "";
      for (var index = 0; index < totalPages(); index++) {
        var dot = document.createElement("span");
        dot.className = "carousel-dot";
        (function (target) {
          dot.addEventListener("click", function () { goTo(target); });
        })(index);
        dots.appendChild(dot);
      }
      goTo(page);
    }

    prev.addEventListener("click", function () { goTo(page - 1); });
    next.addEventListener("click", function () { goTo(page + 1); });

    var startX = 0;
    viewport.addEventListener("touchstart", function (event) {
      startX = event.touches[0].clientX;
    }, { passive: true });
    viewport.addEventListener("touchend", function (event) {
      var diff = startX - event.changedTouches[0].clientX;
      if (Math.abs(diff) > 50) goTo(page + (diff > 0 ? 1 : -1));
    }, { passive: true });

    wrapper.refresh = renderDots;
    renderDots();
  }

  function buildGallery() {
    var root = document.getElementById("gallery-grid");
    if (!root) return;
    var groups = [
      { key: "gallery.axf", note: "gallery.axfNote", games: AXF },
      { key: "gallery.vxp", note: "gallery.vxpNote", games: VXP }
    ];
    root.innerHTML = "";
    groups.forEach(function (group) {
      var section = document.createElement("div");
      section.className = "gallery-group";

      var title = document.createElement("h3");
      title.className = "gallery-group-title";
      title.textContent = text(I18N[group.key], currentLang);
      var tag = document.createElement("span");
      tag.className = "tag";
      tag.textContent = group.games.length + " FRAMES";
      title.appendChild(tag);

      var note = document.createElement("p");
      note.className = "gallery-group-note";
      note.textContent = text(I18N[group.note], currentLang);

      section.appendChild(title);
      section.appendChild(note);
      section.appendChild(buildCarousel(group.games));
      root.appendChild(section);
    });
  }

  function setupBurger() {
    var burger = document.querySelector(".nav-burger");
    var links = document.querySelector(".nav-links");
    if (!burger || !links) return;
    burger.addEventListener("click", function () { links.classList.toggle("open"); });
    links.querySelectorAll("a").forEach(function (link) {
      link.addEventListener("click", function () { links.classList.remove("open"); });
    });
  }

  var hero = document.getElementById("hero-shot");
  if (hero) hero.src = imageUrl(HERO);

  applyLang(currentLang);
  setupLangToggle();
  setupReveal();
  setupCounters();
  setupBurger();

  var resizeTimer = null;
  window.addEventListener("resize", function () {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(function () {
      document.querySelectorAll(".carousel-wrapper").forEach(function (wrapper) {
        if (wrapper.refresh) wrapper.refresh();
      });
    }, 150);
  });
})();
