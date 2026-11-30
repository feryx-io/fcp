from enum import StrEnum

class BlockReason(StrEnum):
    UNANSWERED = "unanswered"
    WRONG_CREDENTIALS = "wrong_credentials"

    def __str__(self) -> str:
        return str(self.value)
