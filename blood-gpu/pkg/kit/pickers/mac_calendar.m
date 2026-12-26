// How this Mac writes dates and times, for `kit.mac_calendar`: one fact on each line.
#import <Foundation/Foundation.h>

static NSString *pattern(NSLocale *locale, NSString *fields) {
    return [NSDateFormatter dateFormatFromTemplate:fields options:0 locale:locale] ?: @"";
}

uint64_t kit_calendar_facts(uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        NSLocale *locale = NSLocale.autoupdatingCurrentLocale;
        NSCalendar *days = [NSCalendar calendarWithIdentifier:NSCalendarIdentifierGregorian];
        days.locale = locale;
        // The pickers count in the Gregorian calendar, also where the Mac shows another one.
        NSDateFormatter *names = [NSDateFormatter new];
        names.calendar = days;
        names.locale = locale;
        NSMutableArray<NSString *> *facts = [NSMutableArray array];
        [facts addObjectsFromArray:names.monthSymbols];
        [facts addObjectsFromArray:names.standaloneMonthSymbols];
        [facts addObjectsFromArray:names.standaloneWeekdaySymbols];
        [facts addObjectsFromArray:names.veryShortStandaloneWeekdaySymbols];
        // The first weekday that the person chose in System Settings.
        [facts addObject:@(NSCalendar.autoupdatingCurrentCalendar.firstWeekday - 1).stringValue];
        [facts addObject:pattern(locale, @"yMd")];
        [facts addObject:pattern(locale, @"yMMMMEEEEd")];
        [facts addObject:pattern(locale, @"yMMMM")];
        [facts addObject:pattern(locale, @"jmm")];
        [facts addObject:names.AMSymbol];
        [facts addObject:names.PMSymbol];
        NSDateComponents *now = [days components:NSCalendarUnitYear | NSCalendarUnitMonth | NSCalendarUnitDay |
                                                 NSCalendarUnitHour | NSCalendarUnitMinute
                                        fromDate:NSDate.date];
        for (NSNumber *n in @[ @(now.year), @(now.month), @(now.day), @(now.hour), @(now.minute) ])
            [facts addObject:n.stringValue];
        NSData *text = [[facts componentsJoinedByString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding];
        if (text.length > cap) return 0;
        [text getBytes:out length:text.length];
        return text.length;
    }
}
