// devixar.com: light/dark switch, the download for this computer, copy
// buttons, the docs' "On this page" highlight and the documentation search.
(() => {
  const html = document.documentElement;
  const darkQuery = matchMedia("(prefers-color-scheme: dark)");

  // ---------------------------------------------------------------- theme
  const isDark = () => (html.dataset.theme ? html.dataset.theme === "dark" : darkQuery.matches);
  document.querySelector(".theme-toggle")?.addEventListener("click", () => {
    const next = isDark() ? "light" : "dark";
    html.dataset.theme = next;
    try { localStorage.setItem("devixar-theme", next); } catch (_) { /* private mode */ }
  });

  // ---------------------------------------------------------------- download for this computer
  const os = (() => {
    const ua = navigator.userAgent.toLowerCase();
    if (/android|iphone|ipad|ipod/.test(ua)) return null;
    const platform = (navigator.userAgentData?.platform || navigator.platform || ua).toLowerCase();
    if (platform.includes("mac")) return "macos";
    if (platform.includes("win")) return "windows";
    if (platform.includes("linux") || platform.includes("x11")) return "linux";
    return null;
  })();
  if (os) {
    const names = { linux: "Linux", macos: "macOS", windows: "Windows" };
    for (const link of document.querySelectorAll("[data-download]")) {
      link.textContent = `Download for ${names[os]}`;
      link.href = `#download-${os}`;
    }
    document.getElementById(`download-${os}`)?.classList.add("current");
  }

  // ---------------------------------------------------------------- copy buttons
  for (const pre of document.querySelectorAll(".prose pre")) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "copy";
    button.textContent = "Copy";
    button.addEventListener("click", async () => {
      const code = pre.querySelector("code")?.innerText ?? pre.innerText;
      try {
        await navigator.clipboard.writeText(code.replace(/\n$/, ""));
        button.textContent = "Copied";
      } catch (_) {
        button.textContent = "Press Ctrl+C";
      }
      setTimeout(() => (button.textContent = "Copy"), 1600);
    });
    pre.append(button);
  }

  // ---------------------------------------------------------------- docs menu and "On this page"
  const menu = document.querySelector(".docs-menu");
  if (menu && matchMedia("(max-width: 860px)").matches) menu.open = false;

  const tocLinks = [...document.querySelectorAll(".toc a")];
  if (tocLinks.length && "IntersectionObserver" in window) {
    const byId = new Map(tocLinks.map((a) => [decodeURIComponent(a.hash.slice(1)), a]));
    const headings = [...byId.keys()].map((id) => document.getElementById(id)).filter(Boolean);
    const visible = new Set();
    const mark = () => {
      const current = headings.find((h) => visible.has(h)) ||
        [...headings].reverse().find((h) => h.getBoundingClientRect().top < 120) || headings[0];
      for (const a of tocLinks) a.classList.toggle("active", byId.get(current?.id) === a);
    };
    const observer = new IntersectionObserver((entries) => {
      for (const e of entries) (e.isIntersecting ? visible.add(e.target) : visible.delete(e.target));
      mark();
    }, { rootMargin: "-72px 0px -60% 0px" });
    headings.forEach((h) => observer.observe(h));
  }

  // ---------------------------------------------------------------- search
  const box = document.querySelector(".search");
  if (!box) return;
  const input = box.querySelector("input");
  const results = box.querySelector(".search-results");
  const root = box.dataset.root || "";
  let index = null;
  let loading = null;
  let selected = -1;

  // A <script> rather than fetch(), so the search also works from the file system.
  const load = () => {
    if (index) return Promise.resolve(index);
    loading ??= new Promise((resolve, reject) => {
      const script = document.createElement("script");
      script.src = `${root}search-index.js`;
      script.onload = () => resolve((index = window.DEVIXAR_SEARCH || []));
      script.onerror = reject;
      document.head.append(script);
    });
    return loading;
  };

  const escape = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const highlight = (text, terms) => {
    let out = escape(text);
    for (const term of terms) {
      const re = new RegExp(`(${escape(term).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi");
      out = out.replace(re, "<mark>$1</mark>");
    }
    return out;
  };
  const snippet = (text, terms) => {
    const lower = text.toLowerCase();
    const at = Math.max(0, Math.min(...terms.map((t) => { const i = lower.indexOf(t); return i < 0 ? Infinity : i; })));
    const start = Number.isFinite(at) ? Math.max(0, at - 50) : 0;
    const piece = text.slice(start, start + 170);
    return (start > 0 ? "…" : "") + piece + (start + 170 < text.length ? "…" : "");
  };

  const search = (query) => {
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (!terms.length) return [];
    const found = [];
    for (const entry of index) {
      const heading = `${entry.h}`.toLowerCase();
      const title = `${entry.t}`.toLowerCase();
      const text = `${entry.x}`.toLowerCase();
      let score = 0;
      for (const term of terms) {
        const inHeading = heading.includes(term);
        const inTitle = title.includes(term);
        if (!inHeading && !inTitle && !text.includes(term)) { score = -1; break; }
        score += (inHeading ? 12 : 0) + (inTitle ? 5 : 0) + 1;
      }
      if (score > 0) found.push({ entry, score });
    }
    return found.sort((a, b) => b.score - a.score).slice(0, 10);
  };

  const show = (query) => {
    const found = search(query);
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
    selected = -1;
    results.innerHTML = found.length
      ? found.map(({ entry }) => {
          const page = entry.h === entry.t ? "" : `<span class="r-page">${escape(entry.t)}</span>`;
          return `<a href="${root}${entry.u}" role="option"><span class="r-head">${highlight(entry.h || entry.t, terms)}${page}</span>` +
            `<span class="r-text">${highlight(snippet(entry.x, terms), terms)}</span></a>`;
        }).join("")
      : `<p class="r-empty">Nothing found for “${escape(query)}”.</p>`;
    results.hidden = false;
  };

  const choose = (i) => {
    const links = [...results.querySelectorAll("a")];
    if (!links.length) return;
    selected = (i + links.length) % links.length;
    links.forEach((a, n) => a.setAttribute("aria-selected", n === selected ? "true" : "false"));
    links[selected].scrollIntoView({ block: "nearest" });
  };

  input.addEventListener("focus", () => load().catch(() => {}));
  input.addEventListener("input", async () => {
    const query = input.value.trim();
    if (!query) { results.hidden = true; return; }
    await load();
    if (input.value.trim() === query) show(query);
  });
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") { e.preventDefault(); choose(selected + 1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); choose(selected - 1); }
    else if (e.key === "Enter") {
      const link = results.querySelectorAll("a")[Math.max(0, selected)];
      if (link) location.href = link.href;
    } else if (e.key === "Escape") { results.hidden = true; input.blur(); }
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "/" && !/input|textarea|select/i.test(document.activeElement?.tagName || "")) {
      e.preventDefault();
      input.focus();
    }
  });
  document.addEventListener("click", (e) => { if (!box.contains(e.target)) results.hidden = true; });
})();
