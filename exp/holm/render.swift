// render.swift out.png spec.json — spec: {width, lines:[{font: path-or-psname, size, text, gap?}], smooth?}
import Foundation
import CoreText
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers
let args = CommandLine.arguments
let spec = try! JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: args[2]))) as! [String: Any]
let lines = spec["lines"] as! [[String: Any]]
let width = spec["width"] as! Double
// Fonts given by path are loaded straight from the file, so same-named or sibling fonts can never be substituted.
var loaded: [String: CGFont] = [:]
func font(_ f: String, _ size: Double) -> CTFont {
    if !f.hasPrefix("/") { return CTFontCreateWithName(f as CFString, size, nil) }
    if loaded[f] == nil { loaded[f] = CGFont(CGDataProvider(url: URL(fileURLWithPath: f) as CFURL)!)! }
    return CTFontCreateWithGraphicsFont(loaded[f]!, size, nil, nil)
}
var height = 20.0
for l in lines { height += (l["size"] as! Double) * 1.45 + (l["gap"] as? Double ?? 0) }
let scale = 2.0
let ctx = CGContext(data: nil, width: Int(width * scale), height: Int(height * scale), bitsPerComponent: 8, bytesPerRow: 0,
                    space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
ctx.scaleBy(x: scale, y: scale)
ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1)); ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
ctx.setShouldSmoothFonts(false); ctx.setAllowsFontSmoothing(false)
var y = height - 10
for l in lines {
    let size = l["size"] as! Double
    y -= (l["gap"] as? Double ?? 0) + size * 1.45
    let font = font(l["font"] as! String, size)
    let g = l["gray"] as? Double ?? 0.1
    let attr: [NSAttributedString.Key: Any] = [NSAttributedString.Key(kCTFontAttributeName as String): font,
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): CGColor(red: g, green: g, blue: g, alpha: 1)]
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: l["text"] as! String, attributes: attr))
    ctx.textPosition = CGPoint(x: 14, y: y + size * 0.4)
    CTLineDraw(line, ctx)
}
let img = ctx.makeImage()!
let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: args[1]) as CFURL, UTType.png.identifier as CFString, 1, nil)!
CGImageDestinationAddImage(dest, img, nil); CGImageDestinationFinalize(dest)
