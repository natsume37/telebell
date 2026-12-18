/** Server-side Node.js 20+. Returns the accepted notification ID. */
export async function notify(
  content: string,
  options: { title?: string; idempotencyKey?: string } = {},
): Promise<number> {
  const key = process.env.TELEBELL_PUSH_KEY;
  const raw = process.env.TELEBELL_URL ?? "http://127.0.0.1:8787/notify";
  if (!key || !/^[!-~]{24,256}$/.test(key)) throw new Error("Invalid TELEBELL_PUSH_KEY");
  const url = URL.canParse(raw) ? new URL(raw) : null;
  if (!url || !["http:", "https:"].includes(url.protocol) || !url.pathname.endsWith("/notify")
      || url.username || url.password || url.search || url.hash) {
    throw new Error("Invalid TELEBELL_URL");
  }
  const headers: Record<string, string> = {
    Authorization: "Bearer " + key,
    "Content-Type": "application/json",
  };
  if (options.idempotencyKey !== undefined) {
    if (!/^[!-~]{1,128}$/.test(options.idempotencyKey)) throw new Error("Invalid event ID");
    headers["Idempotency-Key"] = options.idempotencyKey;
  }

  const response = await fetch(url, {
    method: "POST",
    headers,
    redirect: "error",
    signal: AbortSignal.timeout(5000),
    body: JSON.stringify({ content, title: options.title }),
  }).catch(() => { throw new Error("TeleBell request failed"); });
  if (response.status !== 202) {
    await response.body?.cancel();
    throw new Error("TeleBell HTTP " + response.status);
  }
  const receipt: unknown = await response.json().catch(() => null);
  const id = receipt && typeof receipt === "object" && "id" in receipt ? receipt.id : null;
  if (typeof id !== "number" || !Number.isSafeInteger(id) || id <= 0) {
    throw new Error("Invalid TeleBell receipt");
  }
  return id;
}
