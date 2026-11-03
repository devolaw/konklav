import Cocoa
import WebKit

let args = CommandLine.arguments
let htmlPath = args[1], testPath = args[2]
let w = Double(args[3])!, h = Double(args[4])!
let testCode = try! String(contentsOfFile: testPath)

class D: NSObject, WKNavigationDelegate {
    var web: WKWebView!
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) {
            webView.evaluateJavaScript("navigator.userAgent + ' | container-queries:' + CSS.supports('container-type','inline-size') + ' | :has:' + CSS.supports('selector(:has(a))') + ' | cqw:' + CSS.supports('width','1cqw')") { r, e in
                print("ENGINE", r ?? e ?? "?")
                webView.callAsyncJavaScript("return await " + testCode, arguments: [:], in: nil, in: .page) { res in
                    switch res {
                    case .success(let v): print(v as? String ?? "\(v ?? "nil")")
                    case .failure(let err): print("ERROR", err)
                    }
                    exit(0)
                }
            }
        }
    }
}
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let d = D()
let win = NSWindow(contentRect: NSRect(x: 0, y: 0, width: w, height: h), styleMask: [.titled], backing: .buffered, defer: false)
let cfg = WKWebViewConfiguration()
let web = WKWebView(frame: NSRect(x: 0, y: 0, width: w, height: h), configuration: cfg)
web.navigationDelegate = d
win.contentView = web
win.orderFrontRegardless()
let url = URL(fileURLWithPath: htmlPath)
web.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent())
DispatchQueue.main.asyncAfter(deadline: .now() + 60) { print("TIMEOUT"); exit(2) }
app.run()
