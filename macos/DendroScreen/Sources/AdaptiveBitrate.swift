import Foundation

// Ultra measures delivery of frames that have actually been sent. A quiet
// desktop, time spent encoding and an isolated large IDR are not congestion.
// The encoder queue is the only owner of this state.
struct AdaptiveBitrate {
    let maximum: Int
    let minimum: Int
    private(set) var target: Int
    private let slow: UInt64
    private let fps: Int
    private var start: UInt64?
    private var frames = 0
    private var delayed = 0
    private var bytes = 0
    private var healthy = 0

    init(maximum: Int, fps: Int) {
        self.maximum = maximum
        self.fps = fps
        minimum = min(maximum, max(8_000_000, maximum * 2 / 5))
        target = maximum
        slow = 2_500_000_000 / UInt64(fps)
    }

    // Nanoseconds on the same monotonic clock. The PC confirms receipt on
    // its next pull, so decoder backpressure is included in this signal.
    mutating func delivered(sent: UInt64, now: UInt64, size: Int, key: Bool) -> Int? {
        guard !key, now >= sent else { return nil }
        let epoch = start ?? now
        if start == nil { start = now }
        guard now >= epoch else { return nil }
        let elapsed = now - epoch
        if elapsed > 2_000_000_000 {
            reset(now)
            healthy = 0
            return nil
        }
        frames += 1
        bytes += size
        if now - sent > slow { delayed += 1 }
        guard elapsed >= 1_000_000_000 else { return nil }
        defer { reset(now) }
        let previous = target
        // Use the cost per picture here. The receiver can slow down so
        // much that observed bytes per second hide expensive frames.
        if frames >= 8 && delayed * 4 >= frames && bytes * 8 * fps >= frames * target / 4 {
            // Hold the original raster and drop the bit budget first.
            target = max(minimum, target * 4 / 5)
            healthy = 0
        } else if frames >= 8 && delayed * 10 < frames && target < maximum {
            healthy += 1
            if healthy >= 3 {
                target = min(maximum, target + maximum / 10)
                healthy = 0
            }
        } else {
            healthy = 0
        }
        return target == previous ? nil : target
    }

    private mutating func reset(_ now: UInt64) {
        start = now
        frames = 0
        delayed = 0
        bytes = 0
    }
}
