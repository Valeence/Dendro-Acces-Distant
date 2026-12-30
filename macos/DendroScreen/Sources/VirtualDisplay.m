// macOS offers virtual displays to some systems through optional CoreGraphics
// classes. Resolve at runtime so an incompatible OS can use physical modes.
// Keep Objective-C exceptions on this side of the Swift boundary.
#import "VirtualDisplay.h"
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>

@protocol DendroDescriptor
- (void)setVendorID:(uint32_t)n;
- (void)setProductID:(uint32_t)n;
- (void)setSerialNum:(uint32_t)n;
- (void)setName:(NSString *)name;
- (void)setDispatchQueue:(dispatch_queue_t)queue;
- (void)setMaxPixelsWide:(uint32_t)n;
- (void)setMaxPixelsHigh:(uint32_t)n;
- (void)setSizeInMillimeters:(CGSize)size;
- (void)setRedPrimary:(CGPoint)p;
- (void)setGreenPrimary:(CGPoint)p;
- (void)setBluePrimary:(CGPoint)p;
- (void)setWhitePoint:(CGPoint)p;
@end
@protocol DendroDisplay
- (instancetype)initWithDescriptor:(id)desc;
- (CGDirectDisplayID)displayID;
- (BOOL)applySettings:(id)settings;
@end
@protocol DendroMode
- (instancetype)initWithWidth:(uint32_t)w height:(uint32_t)h refreshRate:(double)hz;
@end
@protocol DendroSettings
- (void)setHiDPI:(uint32_t)value;
- (void)setModes:(NSArray *)modes;
@end

bool DendroSetSize(void *token, uint32_t width, uint32_t height, double hz) {
    @autoreleasepool {
        @try {
            if (width < 320 || width > 5120 || height < 240 || height > 5120 ||
                width * height > 3840 * 2160 || (hz != 60 && hz != 120)) return false;
            id<DendroDisplay> display = (__bridge id)token;
            id<DendroMode> maker = [NSClassFromString(@"CGVirtualDisplayMode") alloc];
            id mode = [maker initWithWidth:width height:height refreshRate:hz];
            id<DendroSettings> settings = [NSClassFromString(@"CGVirtualDisplaySettings") new];
            if (!display || !mode || !settings) return false;
            [settings setHiDPI:0];
            [settings setModes:@[mode]];
            return [display applySettings:settings];
        } @catch (NSException *exception) { return false; }
    }
}

void *DendroNewDisplay(uint32_t width, uint32_t height, double hz, CGDirectDisplayID *displayID) {
    @autoreleasepool {
        @try {
            id<DendroDescriptor> desc = [NSClassFromString(@"CGVirtualDisplayDescriptor") new];
            if (!desc) return NULL;
            [desc setDispatchQueue:dispatch_get_main_queue()];
            [desc setName:@"Dendro Écran"];
            [desc setVendorID:0x444E];
            [desc setProductID:0x1120];
            [desc setSerialNum:0x1120D3];
            [desc setMaxPixelsWide:5120];
            [desc setMaxPixelsHigh:5120];
            [desc setSizeInMillimeters:CGSizeMake(width * 25.4 / 110.0, height * 25.4 / 110.0)];
            [desc setRedPrimary:CGPointMake(0.64,0.33)];
            [desc setGreenPrimary:CGPointMake(0.30,0.60)];
            [desc setBluePrimary:CGPointMake(0.15,0.06)];
            [desc setWhitePoint:CGPointMake(0.3127,0.3290)];
            id<DendroDisplay> factory = [NSClassFromString(@"CGVirtualDisplay") alloc];
            id<DendroDisplay> display = [factory initWithDescriptor:desc];
            if (!display || ![display displayID]) return NULL;
            if (!DendroSetSize((__bridge void *)display,width,height,hz)) return NULL;
            *displayID = [display displayID];
            return (__bridge_retained void *)display;
        } @catch (NSException *exception) { return NULL; }
    }
}

void DendroDropDisplay(void *token) {
    @autoreleasepool {
        if (token) { (void)CFBridgingRelease(token); }
    }
}
