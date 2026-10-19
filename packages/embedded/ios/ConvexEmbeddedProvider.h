#import <Foundation/Foundation.h>
#import <ReactCommon/RCTTurboModule.h>

NS_ASSUME_NONNULL_BEGIN

/// Registers the C++ TurboModule `NativeConvexEmbedded` (`codegenConfig.ios.modulesProvider`).
@interface ConvexEmbeddedProvider : NSObject <RCTModuleProvider>

@end

NS_ASSUME_NONNULL_END
