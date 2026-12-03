from enum import StrEnum

class PstnProviderKind(StrEnum):
    TELNYX = "telnyx"
    TWILIO = "twilio"

    def __str__(self) -> str:
        return str(self.value)
