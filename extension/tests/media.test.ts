import { describe, expect, it } from "vitest";
import {
  classifyMediaResponse,
  forwardableHeaders,
  hlsMasterChildren,
  MIN_MEDIA_FILE_BYTES,
  responseSize,
  sortMedia,
  type DetectedMedia,
} from "../src/shared/media";

const BIG = MIN_MEDIA_FILE_BYTES * 20;

describe("Media detection (EXT-11)", () => {
  it("recognises HLS and DASH manifests by MIME type or extension", () => {
    expect(classifyMediaResponse("https://cdn.example.com/v/master.m3u8?tok=1", undefined, 500)).toBe("hls");
    expect(classifyMediaResponse("https://cdn.example.com/v/master.m3u", "text/plain", 500)).toBe("hls");
    expect(classifyMediaResponse("https://cdn.example.com/play", "application/vnd.apple.mpegurl", 500)).toBe("hls");
    expect(classifyMediaResponse("https://cdn.example.com/play", "application/x-mpegURL; charset=utf-8", 1)).toBe("hls");
    expect(classifyMediaResponse("https://cdn.example.com/m.mpd", "text/xml", 900)).toBe("dash");
    expect(classifyMediaResponse("https://cdn.example.com/m", "application/dash+xml", 900)).toBe("dash");
    expect(classifyMediaResponse("https://cdn.example.com/m", "video/vnd.mpeg.dash.mpd", 900)).toBe("dash");
  });

  it("recognises large progressive media files and chunked <video> streams", () => {
    expect(classifyMediaResponse("https://cdn.example.com/movie.mp4", "video/mp4", BIG)).toBe("file");
    expect(classifyMediaResponse("https://cdn.example.com/get?id=4", "audio/mpeg", BIG)).toBe("file");
    expect(classifyMediaResponse("https://cdn.example.com/stream/video", "video/mp4", undefined, "media")).toBe("file");
  });

  it("ignores segments, small files, ranged URLs and non-media", () => {
    expect(classifyMediaResponse("https://cdn.example.com/seg_001.ts", "video/mp2t", BIG)).toBeNull();
    expect(classifyMediaResponse("https://cdn.example.com/chunk-stream0-00001.m4s", "video/mp4", BIG)).toBeNull();
    expect(classifyMediaResponse("https://cdn.example.com/v/segment-12.mp4", "video/mp4", BIG)).toBeNull();
    expect(classifyMediaResponse("https://cdn.example.com/videoplayback?range=0-1000", "video/mp4", BIG)).toBeNull();
    expect(classifyMediaResponse("https://cdn.example.com/preview.mp4", "video/mp4", 30_000)).toBeNull();
    expect(classifyMediaResponse("https://cdn.example.com/movie.mp4", "video/mp4", undefined)).toBeNull();
    expect(classifyMediaResponse("https://example.com/app.js", "text/javascript", BIG)).toBeNull();
    expect(classifyMediaResponse("blob:https://example.com/x", "video/mp4", BIG)).toBeNull();
  });

  it("reads the total size from Content-Range before Content-Length", () => {
    expect(responseSize([{ name: "Content-Range", value: "bytes 0-1023/5000000" }, { name: "content-length", value: "1024" }])).toBe(5_000_000);
    expect(responseSize([{ name: "Content-Length", value: "2048" }])).toBe(2048);
    expect(responseSize([{ name: "content-range", value: "bytes 0-1/*" }])).toBeUndefined();
  });

  it("lists the child playlists of an HLS master playlist", () => {
    const master = [
      "#EXTM3U",
      '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="en",URI="audio/en.m3u8"',
      '#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,AUDIO="aud"',
      "360/index.m3u8",
      "#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080",
      "https://other.example.com/1080.m3u8",
    ].join("\n");
    expect(hlsMasterChildren(master, "https://cdn.example.com/v/master.m3u8")).toEqual([
      "https://cdn.example.com/v/audio/en.m3u8",
      "https://cdn.example.com/v/360/index.m3u8",
      "https://other.example.com/1080.m3u8",
    ]);
    expect(hlsMasterChildren("#EXTM3U\n#EXTINF:4,\na.ts\n#EXT-X-ENDLIST", "https://a.b/p.m3u8")).toBeNull();
  });

  it("forwards page request headers except browser-managed ones", () => {
    const out = forwardableHeaders([
      { name: "Authorization", value: "Bearer abc" },
      { name: "Origin", value: "https://site.example" },
      { name: "Cookie", value: "secret=1" },
      { name: "Sec-Fetch-Mode", value: "cors" },
      { name: "Range", value: "bytes=0-" },
      { name: "X-Player-Token", value: "t" },
    ]);
    expect(out).toEqual({ Authorization: "Bearer abc", Origin: "https://site.example", "X-Player-Token": "t" });
  });

  it("lists manifests before files", () => {
    const base = { headers: {}, detectedAt: 0 } as const;
    const items: DetectedMedia[] = [
      { ...base, url: "https://a/x.mp4", kind: "file", size: 5 },
      { ...base, url: "https://a/m.m3u8", kind: "hls", detectedAt: 2 },
      { ...base, url: "https://a/y.mp4", kind: "file", size: 9 },
      { ...base, url: "https://a/m.mpd", kind: "dash", detectedAt: 1 },
    ];
    expect(sortMedia(items).map((m) => m.url)).toEqual([
      "https://a/m.m3u8",
      "https://a/m.mpd",
      "https://a/y.mp4",
      "https://a/x.mp4",
    ]);
  });
});
