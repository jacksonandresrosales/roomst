export interface ParsedZoomInput {
  meetingId: string;
  passcode: string;
  host: string;
  displayNameFromUrl?: string;
}

export interface BuildZoomUrlOptions {
  meetingId: string;
  passcode?: string;
  displayName?: string;
  host?: string;
}

const ZOOM_HOST_RE = /^(?:[a-z0-9-]+\.)*zoom\.us$/i;
const DIGITS_ONLY_RE = /^\d{9,11}$/;

/** Encode a UTF-8 string into standard Base64 for Zoom's `un` query parameter. */
export function encodeZoomDisplayName(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "";
  const bytes = new TextEncoder().encode(trimmed);
  let binary = "";
  for (const byte of bytes) {
    binary += String.fromCharCode(byte);
  }
  return btoa(binary);
}

/** Normalize a raw meeting ID string by stripping whitespace and hyphens. */
export function normalizeMeetingId(raw: string): string {
  return raw.replace(/[\s-]+/g, "").trim();
}

/** Format a 9-11 digit meeting ID into readable groups (e.g. `812 3456 7890`). */
export function formatMeetingId(meetingId: string): string {
  const digits = normalizeMeetingId(meetingId);
  if (digits.length === 11) {
    return `${digits.slice(0, 3)} ${digits.slice(3, 7)} ${digits.slice(7)}`;
  }
  if (digits.length === 10) {
    return `${digits.slice(0, 3)} ${digits.slice(3, 6)} ${digits.slice(6)}`;
  }
  if (digits.length === 9) {
    return `${digits.slice(0, 3)} ${digits.slice(3, 6)} ${digits.slice(6)}`;
  }
  return digits;
}

/** Validate that a hostname belongs to `zoom.us` or one of its subdomains. */
export function isValidZoomHost(host: string): boolean {
  return ZOOM_HOST_RE.test(host.trim());
}

/**
 * Parse a Zoom invite URL, `zoommtg://` / `zoomus://` deep link, `--url=...` arg,
 * or raw 9-11 digit meeting ID.
 */
export function parseZoomInput(input: string): ParsedZoomInput | null {
  const stripped = input
    .trim()
    .replace(/^--url=/i, "")
    .replace(/^"+|"+$/g, "")
    .trim();
  if (!stripped) return null;

  const directId = normalizeMeetingId(stripped);
  if (DIGITS_ONLY_RE.test(directId)) {
    return {
      meetingId: directId,
      passcode: "",
      host: "app.zoom.us",
    };
  }

  const candidateUrl = /^[a-z][a-z0-9+.-]*:\/\//i.test(stripped)
    ? stripped
    : `https://${stripped}`;

  let parsed: URL;
  try {
    parsed = new URL(candidateUrl);
  } catch {
    return null;
  }

  const protocol = parsed.protocol.toLowerCase();
  if (
    protocol !== "https:" &&
    protocol !== "http:" &&
    protocol !== "zoommtg:" &&
    protocol !== "zoomus:"
  ) {
    return null;
  }

  const rawHost = parsed.hostname.toLowerCase();
  if (!isValidZoomHost(rawHost)) {
    return null;
  }
  const webHost = rawHost === "zoom.us" ? "app.zoom.us" : rawHost;

  const confno = normalizeMeetingId(parsed.searchParams.get("confno") ?? "");
  const pwd = (parsed.searchParams.get("pwd") ?? "").trim();
  const uname = (parsed.searchParams.get("uname") ?? "").trim() || undefined;

  if (DIGITS_ONLY_RE.test(confno)) {
    return {
      meetingId: confno,
      passcode: pwd,
      host: webHost,
      displayNameFromUrl: uname,
    };
  }

  const pathMatch = parsed.pathname.match(
    /\/(?:j|s|w|wc\/join|wc)\/(\d{9,11})(?:\/|$)/i,
  );
  if (!pathMatch) {
    return null;
  }

  return {
    meetingId: pathMatch[1],
    passcode: pwd,
    host: webHost,
    displayNameFromUrl: uname,
  };
}

/** Build the Zoom Web Client join URL (`https://<host>/wc/<id>/join?...`). */
export function buildZoomWebClientUrl(options: BuildZoomUrlOptions): string {
  const meetingId = normalizeMeetingId(options.meetingId);
  if (!DIGITS_ONLY_RE.test(meetingId)) {
    throw new Error("El ID de reunión debe tener entre 9 y 11 dígitos.");
  }

  const hostCandidate = (options.host ?? "app.zoom.us").trim().toLowerCase();
  const host = isValidZoomHost(hostCandidate) ? hostCandidate : "app.zoom.us";

  const url = new URL(`https://${host}/wc/${meetingId}/join`);
  url.searchParams.set("prefer", "1");

  const passcode = options.passcode?.trim();
  if (passcode) {
    url.searchParams.set("pwd", passcode);
  }

  const encodedName = options.displayName
    ? encodeZoomDisplayName(options.displayName)
    : "";
  if (encodedName) {
    url.searchParams.set("un", encodedName);
  }

  return url.toString();
}
