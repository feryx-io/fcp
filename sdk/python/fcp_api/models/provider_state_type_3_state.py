from enum import StrEnum

class ProviderStateType3State(StrEnum):
    RELEASING = "releasing"

    def __str__(self) -> str:
        return str(self.value)
