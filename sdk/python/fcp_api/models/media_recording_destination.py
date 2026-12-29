from enum import StrEnum

class MediaRecordingDestination(StrEnum):
    FILE = "file"
    SIPREC = "siprec"

    def __str__(self) -> str:
        return str(self.value)
