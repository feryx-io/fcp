from enum import StrEnum

class ProviderStateType1State(StrEnum):
    ACTIVE = "active"

    def __str__(self) -> str:
        return str(self.value)
