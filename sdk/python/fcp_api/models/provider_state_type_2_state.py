from enum import StrEnum

class ProviderStateType2State(StrEnum):
    FAILED = "failed"

    def __str__(self) -> str:
        return str(self.value)
