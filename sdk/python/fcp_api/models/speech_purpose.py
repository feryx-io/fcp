from enum import StrEnum

class SpeechPurpose(StrEnum):
    STT = "stt"
    TTS = "tts"

    def __str__(self) -> str:
        return str(self.value)
