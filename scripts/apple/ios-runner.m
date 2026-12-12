// Production UIKit host. No diagnostic entrypoint, synthetic input or timed exit.
#import <UIKit/UIKit.h>
#import <Flutter/Flutter.h>

@interface FOSSAppDelegate : FlutterAppDelegate
@end

@implementation FOSSAppDelegate
- (BOOL)application:(UIApplication *)application
    didFinishLaunchingWithOptions:(NSDictionary *)launchOptions {
    FlutterViewController *controller = [[FlutterViewController alloc]
        initWithProject:nil nibName:nil bundle:nil];
    self.window = [[UIWindow alloc] initWithFrame:[UIScreen mainScreen].bounds];
    self.window.rootViewController = controller;
    [self.window makeKeyAndVisible];
    return [super application:application didFinishLaunchingWithOptions:launchOptions];
}
@end

int main(int argc, char *argv[]) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass([FOSSAppDelegate class]));
    }
}
