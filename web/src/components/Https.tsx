import { Download, ShieldCheck } from "lucide-react";
import { useEffect } from "react";
import { t } from "../i18n";
import { Sheet } from "./Sheets";

// HTTPS by keepane's local CA (docs/design/voice-https.md §5): the page, on
// http, moves to https at the same address once this device trusts the CA
// (a quiet check in the background); the sheet below says how to install it.

/** Opened on this machine, the page is a secure context already. */
const here = () => ["localhost", "127.0.0.1", "[::1]"].includes(location.hostname);

/** Whether https at `host` answers with a certificate this device takes
 *  (an opaque answer is enough: an untrusted one, or a name this device
 *  cannot look up, fails). */
async function httpsTrusted(host: string): Promise<boolean> {
  const stop = new AbortController();
  const timer = window.setTimeout(() => stop.abort(), 4000);
  try {
    await fetch(`https://${host}/icon.svg`, { mode: "no-cors", cache: "no-store", signal: stop.signal });
    return true;
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
  }
}

/** On http: to https when this device can have it, the key carried in the
 *  address's `#` (never sent anywhere), the pane open kept. First by the
 *  computer's Tailscale name (a real certificate, nothing to install), then
 *  at this same address by keepane's CA (once installed). */
export function useHttpsUpgrade(ca: string | null | undefined, tailnet: string | null | undefined, key: string, pane: string | null) {
  useEffect(() => {
    if ((!ca && !tailnet) || location.protocol !== "http:" || here()) return;
    let stop = false;
    let trying = false;
    const port = location.port ? `:${location.port}` : "";
    const hosts = [tailnet ? tailnet + port : "", ca ? location.host : ""].filter(Boolean);
    const attempt = async () => {
      if (trying || stop) return;
      trying = true;
      try {
        for (const host of hosts) {
          if (!(await httpsTrusted(host)) || stop) continue;
          // What the address said (the place open, `v=`), with the key and
          // the pane as they are now.
          const keep = new URLSearchParams(location.hash.slice(1));
          if (key) keep.set("k", key);
          if (pane) keep.set("p", pane.replace("%", ""));
          const hash = keep.toString();
          location.replace(`https://${host}${location.pathname}${hash ? "#" + hash : ""}`);
          return;
        }
      } finally {
        trying = false;
      }
    };
    // Now, and again each time the page is back in view (the certificate
    // installed meanwhile, in the phone's settings).
    attempt();
    const back = () => document.visibilityState === "visible" && attempt();
    document.addEventListener("visibilitychange", back);
    return () => {
      stop = true;
      document.removeEventListener("visibilitychange", back);
    };
  }, [ca, tailnet, key, pane]);
}

/** Whether the sheet is worth offering: a CA there, the page not secure. */
export const httpsOffered = (ca: string | null | undefined) => !!ca && !window.isSecureContext;

/** How to install the CA on this device, with its fingerprint to check. */
export function HttpsSheet({ open, onClose, fingerprint }: { open: boolean; onClose: () => void; fingerprint: string }) {
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  const android = /Android/.test(navigator.userAgent);
  const steps = ios
    ? [
        t("Download the profile below and allow it.", "下载下面的描述文件，点“允许”。"),
        t("Settings › General › VPN & Device Management: install “keepane on …”.", "设置 › 通用 › VPN 与设备管理：安装“keepane on …”。"),
        t("Settings › General › About › Certificate Trust Settings: turn it on.", "设置 › 通用 › 关于本机 › 证书信任设置：打开它。"),
        t("Come back here: the page moves to https by itself.", "回到这里：页面会自己换到 https。"),
      ]
    : android
      ? [
          t("Download the certificate below.", "下载下面的证书。"),
          t("Settings › Security › Encryption & credentials › Install a certificate › CA certificate: pick it.", "设置 › 安全 › 加密与凭据 › 安装证书 › CA 证书：选它。"),
          t("Come back here: the page moves to https by itself.", "回到这里：页面会自己换到 https。"),
        ]
      : [
          t("Download the certificate below.", "下载下面的证书。"),
          t("Windows: open it › Install Certificate › Current User › Trusted Root Certification Authorities.", "Windows：打开它 › 安装证书 › 当前用户 › 受信任的根证书颁发机构。"),
          t("macOS: open it in Keychain Access, then set it to Always Trust.", "macOS：在“钥匙串访问”里打开，设为“始终信任”。"),
          t("Reload this page: it moves to https by itself.", "刷新这个页面：它会自己换到 https。"),
        ];
  return (
    <Sheet open={open} onClose={onClose} title={t("HTTPS for this page", "这个页面的 HTTPS")}>
      <div className="flex flex-col gap-4 pb-4 text-sm" data-https-sheet>
        <p className="flex gap-2.5 rounded-xl bg-surface p-3">
          <ShieldCheck className="mt-0.5 size-4.5 shrink-0 text-success" />
          <span>
            {t(
              "Install keepane's certificate once: then the microphone records directly, and copying works everywhere. It is made on your computer and can only vouch for private addresses and .local names.",
              "装一次 keepane 的证书：之后话筒能直接录音，复制粘贴也处处能用。证书在你自己的电脑上生成，只能为内网地址和 .local 名字作证。",
            )}
          </span>
        </p>
        <ol className="flex list-decimal flex-col gap-1.5 pl-5">
          {steps.map((s) => (
            <li key={s}>{s}</li>
          ))}
        </ol>
        <div className="flex flex-wrap gap-2">
          <a href={ios ? "/ca.mobileconfig" : "/ca.crt"} download className="button button--sm sweep" data-ca-download>
            <Download className="size-4" />
            {ios ? t("Download the profile", "下载描述文件") : t("Download the certificate", "下载证书")}
          </a>
          {ios ? (
            <a href="/ca.crt" download className="button button--sm button--ghost">
              {t("Or the certificate", "或者下载证书")}
            </a>
          ) : null}
        </div>
        <div>
          <div className="text-xs text-muted">{t("Check the phone shows the same SHA-256 (keepane web ca prints it):", "核对手机上显示的 SHA-256 与此相同（keepane web ca 会打印）：")}</div>
          <code className="mt-1 block font-data text-[11.5px] break-all select-text" data-fingerprint>
            {fingerprint}
          </code>
        </div>
      </div>
    </Sheet>
  );
}
