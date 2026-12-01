from enum import StrEnum

class DeliveryKind(StrEnum):
    TEST = "test"
    VOICEMAIL = "voicemail"

    def __str__(self) -> str:
        return str(self.value)
