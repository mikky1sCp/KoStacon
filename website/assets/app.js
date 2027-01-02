/*
 * KoStacon website shared behaviour (index, status, 404).
 * Progressive enhancement only: every page stays readable with JavaScript off.
 * This file makes no network requests and never builds HTML from strings.
 */
(function () {
  "use strict";

  var DEFAULT_REPO = "https://github.com/mikky1sCp/KoStacon";
  var DEFAULT_RELEASES = "https://github.com/mikky1sCp/KoStacon/releases";
  var PLATFORMS = ["windows", "macos", "linux"];

  function parseHttpUrl(value) {
    if (typeof value !== "string") {
      return null;
    }
    var trimmed = value.trim();
    if (!trimmed) {
      return null;
    }
    try {
      var url = new URL(trimmed);
      if (url.protocol === "http:" || url.protocol === "https:") {
        return url.href;
      }
    } catch (error) {
      return null;
    }
    return null;
  }

  function readOptionalSetting(value) {
    if (value === undefined || value === null) {
      return { state: "empty", url: null };
    }
    if (typeof value !== "string" || value.trim() === "") {
      return { state: "empty", url: null };
    }
    var url = parseHttpUrl(value);
    return url ? { state: "set", url: url } : { state: "invalid", url: null };
  }

  function readConfig() {
    var raw = (window.KOSTACON_CONFIG && typeof window.KOSTACON_CONFIG === "object") ? window.KOSTACON_CONFIG : {};
    var repoUrl = parseHttpUrl(raw.repoUrl) || DEFAULT_REPO;
    var releasesUrl = parseHttpUrl(raw.releasesUrl) || DEFAULT_RELEASES;
    var rawDownloads = (raw.downloads && typeof raw.downloads === "object") ? raw.downloads : {};
    var downloads = {};
    PLATFORMS.forEach(function (platform) {
      downloads[platform] = parseHttpUrl(rawDownloads[platform]);
    });
    return {
      repoUrl: repoUrl,
      releasesUrl: releasesUrl,
      issuesUrl: repoUrl.replace(/\/+$/, "") + "/issues",
      downloads: downloads,
      explorer: readOptionalSetting(raw.explorerUrl),
      discussions: readOptionalSetting(raw.discussionsUrl)
    };
  }

  function setAttributeForAll(selector, attribute, value) {
    var nodes = document.querySelectorAll(selector);
    for (var index = 0; index < nodes.length; index += 1) {
      nodes[index].setAttribute(attribute, value);
    }
  }

  function applyOptionalSlot(setting, slotSelector, linkSelector, noteSelector, invalidMessage) {
    var slots = document.querySelectorAll(slotSelector);
    for (var index = 0; index < slots.length; index += 1) {
      var slot = slots[index];
      var link = slot.querySelector(linkSelector);
      var note = slot.querySelector(noteSelector);
      if (!link || !note) {
        continue;
      }
      if (setting.state === "set") {
        link.setAttribute("href", setting.url);
        link.hidden = false;
        note.hidden = true;
      } else if (setting.state === "invalid") {
        link.hidden = true;
        note.textContent = invalidMessage;
        note.hidden = false;
      }
    }
  }

  function applyConfig(config) {
    setAttributeForAll('[data-link="repo"]', "href", config.repoUrl);
    setAttributeForAll('[data-link="releases"]', "href", config.releasesUrl);
    setAttributeForAll('[data-link="issues"]', "href", config.issuesUrl);

    var downloadLinks = document.querySelectorAll("[data-download-platform]");
    for (var index = 0; index < downloadLinks.length; index += 1) {
      var link = downloadLinks[index];
      var platform = link.getAttribute("data-download-platform");
      var target = (platform && config.downloads[platform]) ? config.downloads[platform] : config.releasesUrl;
      link.setAttribute("href", target);
    }

    applyOptionalSlot(
      config.explorer,
      "[data-explorer-slot]",
      "[data-explorer-link]",
      "[data-explorer-note]",
      "Explorer link unavailable: explorerUrl in assets/config.js is not a valid http(s) URL."
    );
    applyOptionalSlot(
      config.discussions,
      "[data-discussions-slot]",
      "[data-discussions-link]",
      "[data-discussions-note]",
      "Discussion link unavailable: discussionsUrl in assets/config.js is not a valid http(s) URL."
    );
  }

  function hardenExternalLinks() {
    var anchors = document.querySelectorAll("a[href]");
    for (var index = 0; index < anchors.length; index += 1) {
      var anchor = anchors[index];
      var href = anchor.getAttribute("href");
      if (!href || href.charAt(0) === "#") {
        continue;
      }
      var url;
      try {
        url = new URL(href, window.location.href);
      } catch (error) {
        continue;
      }
      if (url.protocol !== "http:" && url.protocol !== "https:") {
        continue;
      }
      if (url.origin === window.location.origin) {
        continue;
      }
      var tokens = (anchor.getAttribute("rel") || "").split(/\s+/).filter(Boolean);
      ["noopener", "noreferrer"].forEach(function (token) {
        if (tokens.indexOf(token) === -1) {
          tokens.push(token);
        }
      });
      anchor.setAttribute("rel", tokens.join(" "));
    }
  }

  function setCurrentYear() {
    var nodes = document.querySelectorAll("[data-current-year]");
    var year = String(new Date().getFullYear());
    for (var index = 0; index < nodes.length; index += 1) {
      nodes[index].textContent = year;
    }
  }

  function enhanceCodeBlocks() {
    var blocks = document.querySelectorAll("pre.code-block");
    if (!blocks.length) {
      return;
    }
    var announcer = document.getElementById("copy-announcer");
    if (!announcer) {
      announcer = document.createElement("p");
      announcer.id = "copy-announcer";
      announcer.className = "visually-hidden";
      announcer.setAttribute("role", "status");
      announcer.setAttribute("aria-live", "polite");
      document.body.appendChild(announcer);
    }

    for (var index = 0; index < blocks.length; index += 1) {
      var pre = blocks[index];
      var code = pre.querySelector("code");
      if (!code || !pre.parentNode || (pre.parentNode.classList && pre.parentNode.classList.contains("code-frame"))) {
        continue;
      }
      var frame = document.createElement("div");
      frame.className = "code-frame";
      pre.parentNode.insertBefore(frame, pre);

      var toolbar = document.createElement("div");
      toolbar.className = "code-toolbar";
      var button = document.createElement("button");
      button.type = "button";
      button.className = "copy-button";
      button.textContent = "Copy";
      button.setAttribute("aria-label", "Copy this code block to clipboard");
      toolbar.appendChild(button);
      frame.appendChild(toolbar);
      frame.appendChild(pre);

      button.addEventListener("click", function (event) {
        var targetButton = event.currentTarget;
        var targetCode = targetButton.parentNode.parentNode.querySelector("pre.code-block code");
        if (!targetCode) {
          return;
        }
        var text = targetCode.textContent.replace(/\s+$/, "");
        if (!navigator.clipboard || typeof navigator.clipboard.writeText !== "function") {
          announcer.textContent = "Copy is not available in this browser. Select the command and copy it manually.";
          return;
        }
        navigator.clipboard.writeText(text).then(function () {
          targetButton.textContent = "Copied";
          announcer.textContent = "Code block copied to clipboard.";
          window.setTimeout(function () {
            targetButton.textContent = "Copy";
          }, 2000);
        }).catch(function () {
          announcer.textContent = "Copy failed. Select the command and copy it manually.";
        });
      });
    }
  }

  function runSafely(label, action) {
    try {
      action();
    } catch (error) {
      if (window.console && typeof window.console.error === "function") {
        window.console.error("KoStacon site: " + label + " failed.", error);
      }
    }
  }

  function init() {
    var config = readConfig();
    runSafely("link configuration", function () {
      applyConfig(config);
    });
    runSafely("external link hardening", hardenExternalLinks);
    runSafely("footer year", setCurrentYear);
    runSafely("copy buttons", enhanceCodeBlocks);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }
})();
