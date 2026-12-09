import test from "node:test";
import assert from "node:assert/strict";
import {
  buildZoomWebClientUrl,
  encodeZoomDisplayName,
  formatMeetingId,
  parseZoomInput,
} from "../src/zoomParser.ts";

test("parses standard zoom.us invite URL with passcode", () => {
  const parsed = parseZoomInput("https://us02web.zoom.us/j/81234567890?pwd=SecretPass123");
  assert.deepEqual(parsed, {
    meetingId: "81234567890",
    passcode: "SecretPass123",
    host: "us02web.zoom.us",
    displayNameFromUrl: undefined,
  });
});

test("parses raw numeric ID with spaces and dashes", () => {
  const parsed = parseZoomInput("812 3456-7890");
  assert.deepEqual(parsed, {
    meetingId: "81234567890",
    passcode: "",
    host: "app.zoom.us",
  });
});

test("parses zoommtg and --url= prefixed deep links", () => {
  const parsed = parseZoomInput(
    "--url=zoommtg://us04web.zoom.us/join?action=join&confno=9911223344&pwd=abc&uname=Jackson",
  );
  assert.deepEqual(parsed, {
    meetingId: "9911223344",
    passcode: "abc",
    host: "us04web.zoom.us",
    displayNameFromUrl: "Jackson",
  });
});

test("parses webinar /w/ URLs", () => {
  const parsed = parseZoomInput("https://us06web.zoom.us/w/85512345678?pwd=web");
  assert.deepEqual(parsed, {
    meetingId: "85512345678",
    passcode: "web",
    host: "us06web.zoom.us",
    displayNameFromUrl: undefined,
  });
});

test("formats meeting IDs cleanly", () => {
  assert.equal(formatMeetingId("81234567890"), "812 3456 7890");
  assert.equal(formatMeetingId("9911223344"), "991 122 3344");
  assert.equal(formatMeetingId("123456789"), "123 456 789");
});

test("rejects non-zoom domain", () => {
  assert.equal(parseZoomInput("https://evil.example.com/j/81234567890"), null);
  assert.equal(parseZoomInput("https://notzoom.us/j/81234567890"), null);
});

test("builds Zoom Web Client URL with UTF-8 Base64 display name", () => {
  const url = buildZoomWebClientUrl({
    meetingId: "812 3456 7890",
    passcode: "xyz",
    displayName: "Jackson Ocaña",
    host: "us05web.zoom.us",
  });
  const parsed = new URL(url);
  assert.equal(parsed.origin, "https://us05web.zoom.us");
  assert.equal(parsed.pathname, "/wc/81234567890/join");
  assert.equal(parsed.searchParams.get("prefer"), "1");
  assert.equal(parsed.searchParams.get("pwd"), "xyz");
  assert.equal(parsed.searchParams.get("un"), encodeZoomDisplayName("Jackson Ocaña"));
});
