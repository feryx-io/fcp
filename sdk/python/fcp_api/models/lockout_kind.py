from enum import StrEnum

class LockoutKind(StrEnum):
    ACCOUNT = "account"
    SOURCE = "source"
    UNKNOWN_ACCOUNT = "unknown_account"

    def __str__(self) -> str:
        return str(self.value)
