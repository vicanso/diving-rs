function triggerAnchorDownload(href, filename) {
  const a = document.createElement("a");
  a.href = href;
  a.download = filename || "download";
  a.style.display = "none";
  document.body.appendChild(a);
  a.click();
  a.remove();
}

function triggerBlobDownload(blob, filename) {
  const objUrl = URL.createObjectURL(blob);
  triggerAnchorDownload(objUrl, filename);
  setTimeout(() => URL.revokeObjectURL(objUrl), 1000);
}

export function createHost() {
  return {
    async call(name, args) {
      const payload = args ?? {};
      if (name === "downloadText") {
        const mime = payload.mime || "text/plain;charset=utf-8";
        const content = String(payload.content ?? "");
        const blob = new Blob([content], { type: mime });
        triggerBlobDownload(blob, payload.filename || "download.txt");
        return { ok: true };
      }

      if (name === "downloadUrl") {
        const url = String(payload.url ?? "");
        const filename = payload.filename || "download";
        const token = typeof payload.token === "string" ? payload.token.trim() : "";
        const authRequired = Boolean(payload.authRequired);

        if (!token && !authRequired) {
          triggerAnchorDownload(url, filename);
          return { ok: true };
        }

        const headers = token ? { Authorization: `Bearer ${token}` } : undefined;
        const resp = await fetch(url, headers ? { headers } : undefined);
        if (resp.status === 401) {
          return {
            ok: false,
            unauthorized: true,
            message: "missing or invalid API token",
          };
        }
        if (!resp.ok) {
          let message = resp.statusText || `HTTP ${resp.status}`;
          try {
            const data = await resp.json();
            if (data && typeof data.message === "string" && data.message.trim()) {
              message = data.message.trim();
            }
          } catch {
            // Ignore non-JSON error responses.
          }
          return { ok: false, message };
        }

        const blob = await resp.blob();
        triggerBlobDownload(blob, filename);
        return { ok: true };
      }

      throw new Error(`unknown host function: ${name}`);
    },
  };
}
