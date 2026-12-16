#import <AppKit/AppKit.h>
#import <Network/Network.h>
#import <UserNotifications/UserNotifications.h>

// One monitor and workspace observer for the lifetime of the menu bar app.
// The main queue serializes callbacks. The Rust receiver does all tunnel work.
void cf_watch(void (*send)(int)) {
    static nw_path_monitor_t monitor;
    monitor = nw_path_monitor_create();
    nw_path_monitor_set_queue(monitor, dispatch_get_main_queue());
    nw_path_monitor_set_update_handler(monitor, ^(nw_path_t path) {
        send(nw_path_get_status(path) == nw_path_status_satisfied ? 1 : 0);
    });
    nw_path_monitor_start(monitor);
    [NSWorkspace.sharedWorkspace.notificationCenter
        addObserverForName:NSWorkspaceDidWakeNotification object:nil
        queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification * __unused note) {
            send(2);
        }];
}

static UNNotificationRequest *cf_request(NSString *body) {
    UNMutableNotificationContent *content = [UNMutableNotificationContent new];
    content.title = @"Cloudflared UI";
    content.body = body;
    return [UNNotificationRequest requestWithIdentifier:NSUUID.UUID.UUIDString
                                               content:content trigger:nil];
}

// A foreground app must explicitly opt in to presenting its own alerts.
@interface CFAlertDelegate : NSObject <UNUserNotificationCenterDelegate>
@end

@implementation CFAlertDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))complete {
    if (@available(macOS 11.0, *)) {
        complete(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
    } else {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        complete(UNNotificationPresentationOptionAlert);
#pragma clang diagnostic pop
    }
}
@end

void cf_notify(const char *text) {
    @autoreleasepool {
        // A loose cargo executable has no notification center identity.
        if (![NSBundle.mainBundle.bundlePath.pathExtension isEqualToString:@"app"]) return;
        UNNotificationRequest *request = cf_request([NSString stringWithUTF8String:text]);
        dispatch_async(dispatch_get_main_queue(), ^{
            static CFAlertDelegate *delegate;
            if (!delegate) delegate = [CFAlertDelegate new];
            UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
            center.delegate = delegate;
            [center requestAuthorizationWithOptions:UNAuthorizationOptionAlert
                                  completionHandler:^(BOOL granted, NSError * __unused error) {
                if (granted) [center addNotificationRequest:request withCompletionHandler:nil];
            }];
        });
    }
}


// Darwin's monotonic clock includes time asleep and ignores wall clock edits.
uint64_t cf_continuous_ns(void) {
    return clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);
}
