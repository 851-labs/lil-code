// The Mac's voice reads a text aloud. One reading at a time, on the main thread.
#import <AVFAudio/AVFAudio.h>
#include <stdlib.h>

/// The voice starts a moment after it is asked, so `isSpeaking` can't tell the end. This can.
@interface PixelbookVoice : NSObject <AVSpeechSynthesizerDelegate>
@end

static AVSpeechSynthesizer *voice;
static PixelbookVoice *listener;

void pixelbook_voice_stop(void) {
    voice.delegate = nil;
    [voice stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    voice = nil;
}

@implementation PixelbookVoice
- (void)speechSynthesizer:(AVSpeechSynthesizer *)done didFinishSpeechUtterance:(AVSpeechUtterance *)said {
    dispatch_async(dispatch_get_main_queue(), ^{
      if (done == voice) pixelbook_voice_stop();
    });
}
@end

/// `words` is UTF-8. It replaces what is being read. Replays run in the background and are silent.
void pixelbook_voice_read(const unsigned char *words, uint64_t len) {
    pixelbook_voice_stop();
    NSString *text = [[NSString alloc] initWithBytes:words length:len encoding:NSUTF8StringEncoding];
    if (!text) return;
    AVSpeechUtterance *said = [AVSpeechUtterance speechUtteranceWithString:text];
    const char *background = getenv("MISO_BACKGROUND");
    if (background && background[0] == '1') said.volume = 0;
    if (!listener) listener = [PixelbookVoice new];
    voice = [AVSpeechSynthesizer new];
    voice.delegate = listener;
    [voice speakUtterance:said];
}

bool pixelbook_voice_reads(void) { return voice != nil; }
