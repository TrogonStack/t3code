#import <WebKit/WebKit.h>
#include <poll.h>

// Only static code runs in the windowless page. The parent handles all HTTP and
// exchanges a length-prefixed settings object, SDP offer, answer and JPEGs.
#define JS(...) @#__VA_ARGS__

static NSDictionary *receiveObject(void) {
    uint32_t size;
    if (fread(&size, sizeof(size), 1, stdin) != 1) return nil;
    size = ntohl(size);
    if (!size || size > 256 * 1024) return nil;
    NSMutableData *data = [NSMutableData dataWithLength:size];
    if (fread(data.mutableBytes, size, 1, stdin) != 1) return nil;
    id object = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    return [object isKindOfClass:NSDictionary.class] ? object : nil;
}

static bool sendPacket(NSData *data) {
    if (!data.length || data.length > 8 * 1024 * 1024) return false;
    uint32_t size = htonl((uint32_t)data.length);
    return fwrite(&size, sizeof(size), 1, stdout) == 1 &&
           fwrite(data.bytes, data.length, 1, stdout) == 1 && !fflush(stdout);
}

static id evaluate(WKWebView *web, NSString *code, NSDictionary *args) {
    __block id result;
    __block bool done = false;
    [web callAsyncJavaScript:code arguments:args inFrame:nil inContentWorld:WKContentWorld.pageWorld
        completionHandler:^(id value, NSError *error) {
            result = error ? nil : value;
            done = true;
        }];
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:12];
    while (!done && deadline.timeIntervalSinceNow > 0) {
        [NSRunLoop.mainRunLoop runMode:NSDefaultRunLoopMode beforeDate:deadline];
    }
    return result;
}

static WKWebView *receiverPage(void) {
    WKWebViewConfiguration *config = [WKWebViewConfiguration new];
    config.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    if (@available(macOS 14.0, *)) {
        config.preferences.inactiveSchedulingPolicy = WKInactiveSchedulingPolicyNone;
    }
    WKWebView *web = [[WKWebView alloc] initWithFrame:NSZeroRect configuration:config];
    [web loadHTMLString:@"<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; base-uri 'none'; form-action 'none'\"><body>"
                baseURL:[NSURL URLWithString:@"https://device-video.invalid/"]];
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:5];
    while (web.loading && deadline.timeIntervalSinceNow > 0) {
        [NSRunLoop.mainRunLoop runMode:NSDefaultRunLoopMode beforeDate:deadline];
    }
    return web.loading ? nil : web;
}

int main(void) {
    @autoreleasepool {
        NSDictionary *settings = receiveObject();
        if (!settings) return 1;
        WKWebView *web = receiverPage();
        if (!web) return 1;
        NSString *sdp = evaluate(web, JS(
            if (typeof ImageCapture !== 'function' || !ImageCapture.prototype.grabFrame) return null;
            const peer = window.peer = new RTCPeerConnection({
                iceServers: settings.iceServers ?? [],
                iceTransportPolicy: settings.iceTransportPolicy ?? 'all'
            });
            const source = peer.addTransceiver('video', { direction: 'recvonly' });
            const codecs = RTCRtpReceiver.getCapabilities('video')?.codecs ?? [];
            const priority = c => c.mimeType.toLowerCase() === 'video/h264' ? 0 : 1;
            if (codecs.length) source.setCodecPreferences(codecs.sort((a,b) => priority(a) - priority(b)));
            peer.ontrack = event => { window.capture = new ImageCapture(event.track); };
            window.canvas = document.createElement('canvas');
            await peer.setLocalDescription(await peer.createOffer());
            if (peer.iceGatheringState !== 'complete') await new Promise(resolve => {
                peer.onicegatheringstatechange = () => {
                    if (peer.iceGatheringState === 'complete') resolve();
                };
                setTimeout(resolve, 6000);
            });
            return peer.localDescription.sdp;
        ), @{@"settings": settings});
        if (![sdp isKindOfClass:NSString.class] || !sendPacket([sdp dataUsingEncoding:NSUTF8StringEncoding]))
            return 1;
        NSDictionary *answer = receiveObject();
        if (!answer || ![answer[@"type"] isEqual:@"answer"]) return 1;
        if (!evaluate(web, JS(await peer.setRemoteDescription(answer); return true;), @{@"answer":answer}))
            return 1;
        // The pipe closes even if the parent exits while the peer has stopped sending frames.
        struct pollfd parent = {.fd = STDIN_FILENO, .events = POLLIN};
        while (true) {
            @autoreleasepool {
                if (poll(&parent, 1, 0) > 0) return 0;
                NSString *jpeg = evaluate(web, JS(
                    if (peer.connectionState === 'failed' || peer.connectionState === 'closed') return null;
                    if (!window.capture) return "";
                    const stats = await peer.getStats();
                    const video = Array.from(stats.values()).find(s => s.type === 'inbound-rtp');
                    if (!video?.framesDecoded || video.framesDecoded === window.last) return "";
                    const bitmap = await capture.grabFrame();
                    try {
                        if (!bitmap.width || !bitmap.height || bitmap.width > 4096 || bitmap.height > 4096) return null;
                        if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
                        if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
                        canvas.getContext('2d').drawImage(bitmap, 0, 0);
                        window.last = video.framesDecoded;
                        return canvas.toDataURL('image/jpeg', 0.9).split(',')[1];
                    } finally {
                        bitmap.close();
                    }
                ), @{});
                if (![jpeg isKindOfClass:NSString.class]) return 1;
                if (jpeg.length && !sendPacket([[NSData alloc] initWithBase64EncodedString:jpeg options:0]))
                    return 1;
                [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:1.0 / 30]];
            }
        }
    }
}
