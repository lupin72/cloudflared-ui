// Regenerate from the repository root with: swift scripts/icons.swift
import AppKit

let root = URL(fileURLWithPath: "src-tauri/icons", isDirectory: true)
let set = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".iconset")
try FileManager.default.createDirectory(at: set, withIntermediateDirectories: false)
defer { try? FileManager.default.removeItem(at: set) }

// Keep the mark in the header as the single source for the cloud and tunnel.
let header = try String(contentsOfFile: "ui/index.html", encoding: .utf8)
let mark = String(header.components(separatedBy: "<header class=\"app-header\">")[1]
    .components(separatedBy: "<path d=\"")[1].prefix { $0 != "\"" })
let tile = """
<defs>
  <linearGradient id="orange" x1="30%" y1="0%" x2="65%" y2="100%">
    <stop stop-color="#ffb932"/><stop offset=".48" stop-color="#ff8010"/>
    <stop offset="1" stop-color="#f44307"/>
  </linearGradient>
  <linearGradient id="rim" x2="0%" y2="100%">
    <stop stop-color="white" stop-opacity=".55"/>
    <stop offset=".45" stop-color="white" stop-opacity="0"/>
    <stop offset="1" stop-color="#9f2200" stop-opacity=".32"/>
  </linearGradient>
</defs>
<path fill="url(#orange)" stroke="url(#rim)" stroke-width="5"
  d="M398 102H626C738 102 794 102 841 135Q884 165 906 222C922 266 922 311 922 398
  V626C922 738 922 794 889 841Q859 884 802 906C758 922 713 922 626 922
  H398C286 922 230 922 183 889Q140 859 118 802C102 758 102 713 102 626
  V398C102 286 102 230 135 183Q165 140 222 118C266 102 311 102 398 102Z"/>
"""
func png(_ pixels: Int, tray: Bool = false) throws -> Data {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 32)!
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    func draw(_ body: String, size: Int, shadow: CGFloat = 0) {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 \(size) \(size)'>\(body)</svg>"
        let image = NSImage(data: Data(svg.utf8))!
        image.cacheMode = .never
        let scale = CGFloat(pixels) / 1024
        if shadow > 0 {
            NSGraphicsContext.current!.cgContext.setShadow(offset: CGSize(width: 0, height: -shadow * scale),
                blur: shadow * 2 * scale, color: NSColor.black.withAlphaComponent(0.23).cgColor)
        }
        image.draw(in: NSRect(x: 0, y: 0, width: pixels, height: pixels))
    }
    if tray {
        draw("<path d='\(mark)'/>", size: 32)
    } else {
        draw(tile, size: 1024, shadow: 13)
        draw("<path fill='white' transform='translate(160 178) scale(22)' d='\(mark)'/>", size: 1024, shadow: 8)
    }
    return bitmap.representation(using: .png, properties: [:])!
}

try png(36, tray: true).write(to: root.appendingPathComponent("tray.png"))
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = "icon_\(size)x\(size)\(scale == 2 ? "@2x" : "").png"
        let data = try png(size * scale)
        try data.write(to: set.appendingPathComponent(name))
        if size == 512 && scale == 2 { try data.write(to: root.appendingPathComponent("icon.png")) }
    }
}
let tool = Process()
tool.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
tool.arguments = ["-c", "icns", set.path, "-o", root.appendingPathComponent("icon.icns").path]
try tool.run()
tool.waitUntilExit()
if tool.terminationStatus != 0 { exit(tool.terminationStatus) }
