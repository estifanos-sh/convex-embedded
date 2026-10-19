#import "ConvexEmbeddedProvider.h"

#import <ReactCommon/CallInvoker.h>
#import <ReactCommon/TurboModule.h>

#import "NativeConvexEmbedded.h"

@implementation ConvexEmbeddedProvider

- (std::shared_ptr<facebook::react::TurboModule>)getTurboModule:
    (const facebook::react::ObjCTurboModule::InitParams &)params
{
  return std::make_shared<facebook::react::NativeConvexEmbedded>(params.jsInvoker);
}

@end
