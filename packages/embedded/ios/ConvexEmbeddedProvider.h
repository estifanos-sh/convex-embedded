#import <Foundation/Foundation.h>
#import <React/RCTBridgeModule.h>
#import <ReactCommon/RCTTurboModule.h>

NS_ASSUME_NONNULL_BEGIN

/// Registers the C++ TurboModule `NativeConvexEmbedded` (`codegenConfig.ios.modulesProvider`). It
/// is an Objective-C module too, so the turbo module manager hands it the module registry, which
/// reaches React Native's blob module in both architectures.
@interface ConvexEmbeddedProvider : NSObject <RCTBridgeModule, RCTTurboModule>

@end

NS_ASSUME_NONNULL_END
