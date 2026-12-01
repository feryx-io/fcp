from enum import StrEnum

class LockoutKind(StrEnum):
    ACCOUNT = "account"
    HOTELING_PIN = "hoteling_pin"
    SOURCE = "source"
    UNKNOWN_ACCOUNT = "unknown_account"
    VOICEMAIL_PIN = "voicemail_pin"

    def __str__(self) -> str:
        return str(self.value)
