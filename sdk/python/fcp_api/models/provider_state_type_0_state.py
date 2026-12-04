from enum import StrEnum

class ProviderStateType0State(StrEnum):
    ORDERING = "ordering"

    def __str__(self) -> str:
        return str(self.value)
