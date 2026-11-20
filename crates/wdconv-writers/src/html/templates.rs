use minijinja::{AutoEscape, Environment};
use wdconv_core::{Error, Result};

pub const DEFAULT_CSS: &str = r#"
:root {
  --bg: #ffffff;
  --text: #24292f;
  --sidebar-bg: #f6f8fa;
  --border: #d0d7de;
  --accent: #0969da;
  --accent-hover: #044289;
  --code-bg: #f6f8fa;
  --blockquote-border: #d0d7de;
  --blockquote-text: #57606a;
  --table-border: #d0d7de;
  --table-stripe: #f6f8fa;
  --toc-active-bg: #eaeef2;
}

[data-theme="dark"] {
  --bg: #0d1117;
  --text: #c9d1d9;
  --sidebar-bg: #161b22;
  --border: #30363d;
  --accent: #58a6ff;
  --accent-hover: #79c0ff;
  --code-bg: #161b22;
  --blockquote-border: #30363d;
  --blockquote-text: #8b949e;
  --table-border: #30363d;
  --table-stripe: #161b22;
  --toc-active-bg: #21262d;
}

@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --bg: #0d1117;
    --text: #c9d1d9;
    --sidebar-bg: #161b22;
    --border: #30363d;
    --accent: #58a6ff;
    --accent-hover: #79c0ff;
    --code-bg: #161b22;
    --blockquote-border: #30363d;
    --blockquote-text: #8b949e;
    --table-border: #30363d;
    --table-stripe: #161b22;
    --toc-active-bg: #21262d;
  }
}

* { box-sizing: border-box; }
body {
  margin: 0;
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
  font-size: 16px;
  line-height: 1.6;
  color: var(--text);
  background-color: var(--bg);
}

a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; color: var(--accent-hover); }

/* Layout */
.docsite-layout {
  display: flex;
  min-height: 100vh;
}

.docsite-sidebar {
  width: 280px;
  background-color: var(--sidebar-bg);
  border-right: 1px solid var(--border);
  padding: 1.5rem 1rem;
  position: sticky;
  top: 0;
  height: 100vh;
  overflow-y: auto;
  flex-shrink: 0;
  transition: transform 0.2s ease;
}

.sidebar-header { margin-bottom: 1.5rem; }
.book-title { margin: 0; font-size: 1.25rem; font-weight: 700; }
.book-title a { color: inherit; }
.book-authors { margin: 0.25rem 0 0; font-size: 0.875rem; color: var(--blockquote-text); }

.search-box { position: relative; margin-bottom: 1.5rem; }
.search-box input {
  width: 100%;
  padding: 0.5rem 0.75rem;
  border: 1px solid var(--border);
  border-radius: 6px;
  background-color: var(--bg);
  color: var(--text);
  font-size: 0.875rem;
}
.search-results {
  position: absolute;
  top: 100%;
  left: 0;
  right: 0;
  background-color: var(--bg);
  border: 1px solid var(--border);
  border-radius: 6px;
  box-shadow: 0 4px 12px rgba(0,0,0,0.15);
  max-height: 350px;
  overflow-y: auto;
  z-index: 100;
  margin-top: 4px;
}
.search-result-item a { display: block; padding: 0.5rem 0.75rem; border-bottom: 1px solid var(--border); color: inherit; }
.search-result-item a:hover { background-color: var(--toc-active-bg); text-decoration: none; }
.result-title { font-weight: 600; font-size: 0.875rem; color: var(--accent); }
.result-snippet { font-size: 0.75rem; color: var(--blockquote-text); margin-top: 2px; }
.search-empty { padding: 0.75rem; font-size: 0.875rem; color: var(--blockquote-text); text-align: center; }

.toc-list { list-style: none; margin: 0; padding: 0; }
.toc-item { margin: 0.25rem 0; }
.toc-item a { display: block; padding: 0.25rem 0.5rem; border-radius: 4px; color: var(--text); font-size: 0.875rem; }
.toc-item a:hover { background-color: var(--toc-active-bg); text-decoration: none; }
.toc-item.active > a { font-weight: 600; background-color: var(--toc-active-bg); color: var(--accent); }
.toc-depth-1 { padding-left: 0.25rem; font-weight: 600; }
.toc-depth-2 { padding-left: 1.25rem; }
.toc-depth-3 { padding-left: 2.25rem; }
.toc-depth-4 { padding-left: 3.25rem; }

.docsite-main-wrap {
  flex-grow: 1;
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.docsite-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 0.75rem 1.5rem;
  border-bottom: 1px solid var(--border);
}
.sidebar-toggle, .theme-toggle {
  background: none;
  border: 1px solid var(--border);
  color: var(--text);
  padding: 0.25rem 0.5rem;
  border-radius: 4px;
  cursor: pointer;
  font-size: 1rem;
}
.header-title { font-weight: 600; }

.docsite-content {
  flex-grow: 1;
  max-width: 840px;
  width: 100%;
  margin: 0 auto;
  padding: 2rem 1.5rem;
}

.chapter-content { min-height: 60vh; }
.chapter-nav {
  display: flex;
  justify-content: space-between;
  margin-top: 3rem;
  padding-top: 1.5rem;
  border-top: 1px solid var(--border);
}
.nav-prev, .nav-next { font-weight: 600; }

/* Markdown & XHTML element styling */
h1, h2, h3, h4, h5, h6 { margin-top: 1.5em; margin-bottom: 0.5em; font-weight: 600; line-height: 1.25; }
h1 { font-size: 2rem; border-bottom: 1px solid var(--border); padding-bottom: 0.3em; }
h2 { font-size: 1.5rem; border-bottom: 1px solid var(--border); padding-bottom: 0.3em; }
h3 { font-size: 1.25rem; }
p { margin: 1em 0; }
code, pre { font-family: ui-monospace, SFMono-Regular, "SF Mono", Menlo, Consolas, monospace; font-size: 85%; }
pre {
  background-color: var(--code-bg);
  border: 1px solid var(--border);
  border-radius: 6px;
  padding: 1rem;
  overflow-x: auto;
}
pre code { font-size: 100%; background: none; }
:not(pre) > code {
  background-color: var(--code-bg);
  padding: 0.2em 0.4em;
  border-radius: 4px;
}
blockquote {
  margin: 1em 0;
  padding: 0 1em;
  color: var(--blockquote-text);
  border-left: 0.25em solid var(--blockquote-border);
}
table {
  border-collapse: collapse;
  width: 100%;
  margin: 1em 0;
  overflow-x: auto;
  display: block;
}
table th, table td {
  padding: 6px 13px;
  border: 1px solid var(--table-border);
}
table tr:nth-child(2n) { background-color: var(--table-stripe); }
img { max-width: 100%; height: auto; }

/* Single page layout */
.single-page-layout {
  max-width: 860px;
  margin: 0 auto;
  padding: 3rem 1.5rem;
}
.single-header { margin-bottom: 2.5rem; border-bottom: 1px solid var(--border); padding-bottom: 1.5rem; }
.single-toc { margin-bottom: 3rem; background: var(--sidebar-bg); padding: 1.5rem; border-radius: 6px; border: 1px solid var(--border); }
.single-toc h2 { margin-top: 0; }
.chapter-section { margin-bottom: 4rem; }

/* Responsive */
@media (max-width: 768px) {
  .docsite-sidebar {
    position: fixed;
    top: 0;
    left: 0;
    bottom: 0;
    z-index: 1000;
    transform: translateX(-100%);
  }
  .docsite-sidebar.open { transform: translateX(0); }
  .sidebar-overlay {
    display: none;
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    bottom: 0;
    background: rgba(0,0,0,0.5);
    z-index: 999;
  }
  .sidebar-overlay.open { display: block; }
}
"#;

pub const SEARCH_JS: &str = r#"
(function() {
  const input = document.getElementById('search-input');
  const resultsContainer = document.getElementById('search-results');
  if (!input || !resultsContainer) return;

  function doSearch() {
    const q = input.value.trim().toLowerCase();
    if (!q || !window.WDCONV_SEARCH_INDEX || window.WDCONV_SEARCH_INDEX.length === 0) {
      resultsContainer.innerHTML = '';
      resultsContainer.hidden = true;
      return;
    }

    const words = q.split(/\s+/).filter(Boolean);
    const matches = [];

    for (const item of window.WDCONV_SEARCH_INDEX) {
      const titleLower = item.title.toLowerCase();
      const bodyLower = item.body.toLowerCase();
      let score = 0;
      let matched = true;

      for (const w of words) {
        const inTitle = titleLower.indexOf(w);
        const inBody = bodyLower.indexOf(w);
        if (inTitle !== -1) {
          score += 10;
        } else if (inBody !== -1) {
          score += 1;
        } else {
          matched = false;
          break;
        }
      }

      if (matched) {
        let snippet = '';
        const firstMatchPos = bodyLower.indexOf(words[0]);
        if (firstMatchPos !== -1) {
          const start = Math.max(0, firstMatchPos - 40);
          const end = Math.min(item.body.length, firstMatchPos + 80);
          snippet = (start > 0 ? '...' : '') + item.body.slice(start, end).trim() + (end < item.body.length ? '...' : '');
        } else {
          snippet = item.body.slice(0, 100) + '...';
        }
        matches.push({ title: item.title, href: item.href, snippet, score });
      }
    }

    matches.sort((a, b) => b.score - a.score);

    if (matches.length === 0) {
      resultsContainer.innerHTML = '<div class="search-empty">No results found</div>';
      resultsContainer.hidden = false;
      return;
    }

    const html = matches.slice(0, 10).map(m =>
      `<div class="search-result-item">
        <a href="${escapeAttr(m.href)}">
          <div class="result-title">${escapeHtml(m.title)}</div>
          <div class="result-snippet">${escapeHtml(m.snippet)}</div>
        </a>
      </div>`
    ).join('');

    resultsContainer.innerHTML = html;
    resultsContainer.hidden = false;
  }

  function escapeHtml(str) {
    return str.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  }

  function escapeAttr(str) {
    return str.replace(/&/g, '&amp;').replace(/"/g, '&quot;');
  }

  input.addEventListener('input', doSearch);
  input.addEventListener('focus', () => { if (input.value.trim()) doSearch(); });
  document.addEventListener('click', (e) => {
    if (!input.contains(e.target) && !resultsContainer.contains(e.target)) {
      resultsContainer.hidden = true;
    }
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') resultsContainer.hidden = true;
  });
})();
"#;

pub const PAGE_TEMPLATE: &str = r#"<!DOCTYPE html>
<html lang="{{ language }}" dir="{{ direction }}" data-theme="{{ theme }}">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>{{ chapter.title }} — {{ book.title }}</title>
  {% for css in stylesheets %}
  <link rel="stylesheet" href="{{ css }}" />
  {% endfor %}
  {% if embedded_css %}
  <style>
{{ embedded_css | safe }}
  </style>
  {% endif %}
</head>
<body class="docsite-body">
  <div class="docsite-layout">
    <aside class="docsite-sidebar" id="sidebar">
      <div class="sidebar-header">
        <h1 class="book-title"><a href="index.html">{{ book.title }}</a></h1>
        {% if book.authors %}
        <p class="book-authors">{{ book.authors | join(", ") }}</p>
        {% endif %}
      </div>
      {% if search_enabled %}
      <div class="search-box">
        <input type="search" id="search-input" placeholder="Search..." autocomplete="off" />
        <div id="search-results" class="search-results" hidden></div>
      </div>
      {% endif %}
      <nav class="sidebar-nav" aria-label="Table of Contents">
        <ol class="toc-list">
          {% for item in toc %}
          <li class="toc-item toc-depth-{{ item.depth }}{% if item.href == chapter.href %} active{% endif %}">
            <a href="{{ item.href }}">{{ item.title }}</a>
          </li>
          {% endfor %}
        </ol>
      </nav>
    </aside>
    <div class="sidebar-overlay" id="sidebar-overlay"></div>
    <div class="docsite-main-wrap">
      <header class="docsite-header">
        <button id="sidebar-toggle" class="sidebar-toggle" aria-label="Toggle navigation">☰</button>
        <span class="header-title">{{ book.title }}</span>
        <button id="theme-toggle" class="theme-toggle" aria-label="Toggle theme">◐</button>
      </header>
      <main class="docsite-content">
        <article class="chapter-content">
          {{ content_html | safe }}
        </article>
        <nav class="chapter-nav" aria-label="Chapter navigation">
          {% if prev_chapter %}
          <a class="nav-prev" href="{{ prev_chapter.href }}">← {{ prev_chapter.title }}</a>
          {% else %}
          <span class="nav-placeholder"></span>
          {% endif %}
          {% if next_chapter %}
          <a class="nav-next" href="{{ next_chapter.href }}">{{ next_chapter.title }} →</a>
          {% endif %}
        </nav>
      </main>
    </div>
  </div>
  {% if search_enabled %}
  <script src="search_index.js"></script>
  <script src="search.js"></script>
  {% endif %}
  <script>
    (function() {
      const toggle = document.getElementById('sidebar-toggle');
      const sidebar = document.getElementById('sidebar');
      const overlay = document.getElementById('sidebar-overlay');
      if (toggle && sidebar && overlay) {
        function toggleSidebar() {
          sidebar.classList.toggle('open');
          overlay.classList.toggle('open');
        }
        toggle.addEventListener('click', toggleSidebar);
        overlay.addEventListener('click', toggleSidebar);
      }
      const themeBtn = document.getElementById('theme-toggle');
      if (themeBtn) {
        themeBtn.addEventListener('click', function() {
          const current = document.documentElement.getAttribute('data-theme') || 'light';
          const next = current === 'dark' ? 'light' : 'dark';
          document.documentElement.setAttribute('data-theme', next);
          try { localStorage.setItem('wdconv-theme', next); } catch(e) {}
        });
        try {
          const saved = localStorage.getItem('wdconv-theme');
          if (saved) document.documentElement.setAttribute('data-theme', saved);
        } catch(e) {}
      }
    })();
  </script>
</body>
</html>"#;

pub const SINGLE_TEMPLATE: &str = r#"<!DOCTYPE html>
<html lang="{{ language }}" dir="{{ direction }}" data-theme="{{ theme }}">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>{{ book.title }}</title>
  {% for css in stylesheets %}
  <link rel="stylesheet" href="{{ css }}" />
  {% endfor %}
  {% if embedded_css %}
  <style>
{{ embedded_css | safe }}
  </style>
  {% endif %}
</head>
<body class="single-page-body">
  <div class="single-page-layout">
    <header class="single-header">
      <h1 class="book-title">{{ book.title }}</h1>
      {% if book.authors %}
      <p class="book-authors">{{ book.authors | join(", ") }}</p>
      {% endif %}
      {% if book.description %}
      <p class="book-description">{{ book.description }}</p>
      {% endif %}
    </header>
    {% if toc %}
    <nav class="single-toc" aria-label="Table of Contents">
      <h2>Table of Contents</h2>
      <ol class="toc-list">
        {% for item in toc %}
        <li class="toc-item toc-depth-{{ item.depth }}">
          <a href="{{ item.href }}">{{ item.title }}</a>
        </li>
        {% endfor %}
      </ol>
    </nav>
    {% endif %}
    <main class="single-content">
      {% for ch in chapters %}
      <section class="chapter-section" id="{{ ch.anchor_id }}">
        {{ ch.content_html | safe }}
      </section>
      {% endfor %}
    </main>
  </div>
</body>
</html>"#;

/// Create a configured `minijinja::Environment` with autoescape enabled and fuel bounded.
pub fn create_env() -> Result<Environment<'static>> {
    let mut env = Environment::new();
    env.set_auto_escape_callback(|name| {
        if name.ends_with(".html") || name.ends_with(".htm") || name.ends_with(".jinja") {
            AutoEscape::Html
        } else {
            AutoEscape::None
        }
    });
    // Bounded execution fuel to protect against pathological template loops (Spec 05 §5).
    env.set_fuel(Some(50_000));

    env.add_template("page.html", PAGE_TEMPLATE)
        .map_err(|e| Error::Write(format!("failed to load page template: {e}")))?;
    env.add_template("single.html", SINGLE_TEMPLATE)
        .map_err(|e| Error::Write(format!("failed to load single template: {e}")))?;

    Ok(env)
}
