import { describe, expect, it } from "vitest";
import {
  classifyMediaResponse,
  extractYoutubeVideoId,
  forwardableHeaders,
  hlsMasterChildren,
  MIN_MEDIA_FILE_BYTES,
  parseYoutubePlayerResponse,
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

  it("extracts YouTube video IDs from watch, shorts, embed, and youtu.be URLs", () => {
    expect(extractYoutubeVideoId("https://www.youtube.com/watch?v=YE7VzlLtp-4&t=10")).toBe("YE7VzlLtp-4");
    expect(extractYoutubeVideoId("https://youtu.be/LXb3EKWsInQ?si=abc")).toBe("LXb3EKWsInQ");
    expect(extractYoutubeVideoId("https://m.youtube.com/shorts/abcDEF_1234")).toBe("abcDEF_1234");
    expect(extractYoutubeVideoId("https://www.youtube.com/playlist?list=PL123")).toBeNull();
    expect(extractYoutubeVideoId("https://example.com/watch?v=YE7VzlLtp-4")).toBeNull();
  });

  it("parses YouTube playerResponse into sorted variants preferring default non-DRC audio", () => {
    const parsed = parseYoutubePlayerResponse(
      {
        playabilityStatus: { status: "OK" },
        videoDetails: { videoId: "LXb3EKWsInQ", title: "Costa Rica 4K", lengthSeconds: "300", isLive: false },
        streamingData: {
          adaptiveFormats: [
            { itag: 315, mimeType: 'video/webm; codecs="vp9"', width: 3840, height: 2160, fps: 60, averageBitrate: 25_000_000, contentLength: "900000000" },
            { itag: 299, mimeType: 'video/mp4; codecs="avc1.64002a"', width: 1920, height: 1080, fps: 60, averageBitrate: 5_000_000, contentLength: "180000000" },
            { itag: 251, mimeType: 'audio/webm; codecs="opus"', bitrate: 150_000, contentLength: "5000000", isDrc: true, audioTrack: { displayName: "English", audioIsDefault: true } },
            { itag: 140, mimeType: 'audio/mp4; codecs="mp4a.40.2"', bitrate: 130_000, contentLength: "4500000", audioTrack: { displayName: "English", audioIsDefault: true } },
            { itag: 258, mimeType: 'audio/mp4; codecs="mp4a.40.2"', bitrate: 380_000, contentLength: "12000000", audioTrack: { displayName: "Spanish", audioIsDefault: false } },
          ],
        },
      },
      "https://www.youtube.com/watch?v=LXb3EKWsInQ#t=3",
      true,
    );
    expect(parsed).not.toBeNull();
    expect(parsed!.videoId).toBe("LXb3EKWsInQ");
    expect(parsed!.stream.title).toBe("Costa Rica 4K");
    expect(parsed!.stream.manifest_url).toBe("https://www.youtube.com/watch?v=LXb3EKWsInQ");
    expect(parsed!.stream.variants.map((v) => v.label)).toEqual(["2160p60", "1080p60", "Audio only"]);
    expect(parsed!.stream.variants[0].video_id).toBe("315");
    expect(parsed!.stream.variants[0].audio_id).toBe("140");
    expect(parsed!.stream.variants[0].estimated_size).toBe(904_500_000);
    // Without ffmpeg, adaptive-only playerResponse returns null to fall back to yt-dlp
    expect(
      parseYoutubePlayerResponse(
        {
          playabilityStatus: { status: "OK" },
          videoDetails: { videoId: "LXb3EKWsInQ", title: "Costa Rica 4K", lengthSeconds: "300" },
          streamingData: {
            adaptiveFormats: [
              { itag: 299, mimeType: 'video/mp4; codecs="avc1"', width: 1920, height: 1080, fps: 60, bitrate: 5_000_000 },
              { itag: 140, mimeType: 'audio/mp4; codecs="mp4a.40.2"', bitrate: 130_000 },
            ],
          },
        },
        "https://www.youtube.com/watch?v=LXb3EKWsInQ",
        false,
      ),
    ).toBeNull();
  });
});
