import { describe, expect, it } from "vitest";
import { extractExtension, isCapturableScheme, shouldCaptureDownload } from "../src/shared/rules";
import { DEFAULT_RULES } from "../src/shared/types";

describe("URL scheme filtering (EXT-04)", () => {
  it("accepts http and https URLs", () => {
    expect(isCapturableScheme("https://example.com/file.iso")).toBe(true);
    expect(isCapturableScheme("http://cdn.example.org/app.deb")).toBe(true);
  });

  it("skips blob, data, file, and extension URLs", () => {
    expect(isCapturableScheme("blob:https://example.com/1234")).toBe(false);
    expect(isCapturableScheme("data:application/pdf;base64,AAAA")).toBe(false);
    expect(isCapturableScheme("file:///home/user/test.zip")).toBe(false);
    expect(isCapturableScheme("chrome-extension://abcd/file.js")).toBe(false);
    expect(isCapturableScheme("about:blank")).toBe(false);
  });
});

describe("Capture rules evaluation (EXT-03, EXT-08)", () => {
  it("captures matching extensions", () => {
    const res = shouldCaptureDownload(
      { url: "https://releases.ubuntu.com/ubuntu-24.04.iso" },
      DEFAULT_RULES,
    );
    expect(res.capture).toBe(true);
    expect(res.reason).toBe("extension_match");
  });

  it("captures matching MIME prefixes even without extension", () => {
    const res = shouldCaptureDownload(
      { url: "https://cdn.example.com/download?id=99", mime: "video/mp4" },
      DEFAULT_RULES,
    );
    expect(res.capture).toBe(true);
    expect(res.reason).toBe("mime_match");
  });

  it("skips when Alt-key bypass is active", () => {
    const res = shouldCaptureDownload(
      { url: "https://example.com/archive.zip" },
      DEFAULT_RULES,
      true,
    );
    expect(res.capture).toBe(false);
    expect(res.reason).toBe("alt_key_bypass");
  });

  it("respects site block and allow lists", () => {
    const rules = {
      ...DEFAULT_RULES,
      allowSites: ["always.example.com"],
      blockSites: ["never.example.com"],
    };

    expect(
      shouldCaptureDownload({ url: "https://never.example.com/big.iso" }, rules).capture,
    ).toBe(false);
    expect(
      shouldCaptureDownload({ url: "https://sub.always.example.com/noext" }, rules).capture,
    ).toBe(true);
  });

  it("respects minimum file size when browser provides it", () => {
    const rules = { ...DEFAULT_RULES, minSizeBytes: 5 * 1024 * 1024 };
    expect(
      shouldCaptureDownload(
        { url: "https://example.com/small.zip", fileSize: 1024 },
        rules,
      ).capture,
    ).toBe(false);
    expect(
      shouldCaptureDownload(
        { url: "https://example.com/large.zip", fileSize: 20 * 1024 * 1024 },
        rules,
      ).capture,
    ).toBe(true);
  });

  it("extracts extensions cleanly", () => {
    expect(extractExtension("https://example.com/app.AppImage?token=1#top")).toBe("appimage");
    expect(extractExtension("archive.tar.gz")).toBe("gz");
    expect(extractExtension("README")).toBe("");
  });
});
