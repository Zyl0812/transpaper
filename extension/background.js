// 协议名要和桌面端 crates/library/src/brand.rs 的 ID 一致。
const SCHEME = "transpaper";

// 把页面地址换成 PDF 地址；认不出来的原样交给桌面端，由它检查内容是不是 PDF。
function pdfUrl(url) {
  const u = new URL(url);
  if (u.protocol === "http:") u.protocol = "https:";
  if (u.protocol !== "https:") return null;
  if (/(^|\.)arxiv\.org$/.test(u.hostname)) {
    const m = u.pathname.match(/^\/(?:abs|pdf|html)\/(.+?)(?:\.pdf)?\/?$/);
    if (m) return `https://arxiv.org/pdf/${m[1]}`;
  }
  if (u.hostname === "openreview.net" && u.pathname === "/forum") u.pathname = "/pdf";
  u.hash = "";
  return u.href;
}

function open(url, tabId) {
  const pdf = url && pdfUrl(url);
  // 浏览器会先问用户是否允许打开桌面程序。
  if (pdf) chrome.tabs.update(tabId, { url: `${SCHEME}://open?url=${encodeURIComponent(pdf)}` });
}

chrome.action.onClicked.addListener((tab) => open(tab.url, tab.id));

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({ id: "open-link", title: "用 TransPaper 打开链接中的 PDF", contexts: ["link"] });
});
chrome.contextMenus.onClicked.addListener((info, tab) => open(info.linkUrl, tab.id));
