#import "ConvexEmbeddedProvider.h"

#import <ReactCommon/CallInvoker.h>
#import <ReactCommon/TurboModule.h>

#import "NativeConvexEmbedded.h"

namespace convex_embedded {
std::shared_ptr<Platform> applePlatform(NSObject *(^blobs)(void));
}

@implementation ConvexEmbeddedProvider

RCT_EXPORT_MODULE(NativeConvexEmbedded)

@synthesize moduleRegistry = _moduleRegistry;

- (std::shared_ptr<facebook::react::TurboModule>)getTurboModule:
    (const facebook::react::ObjCTurboModule::InitParams &)params
{
  return std::make_shared<facebook::react::NativeConvexEmbedded>(
      params.jsInvoker, convex_embedded::applePlatform(^NSObject * {
        return (NSObject *)[self.moduleRegistry moduleForName:"BlobModule"];
      }));
}

@end
