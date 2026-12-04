from enum import StrEnum

class ProviderStateKind(StrEnum):
    ACTIVE = "active"
    FAILED = "failed"
    ORDERING = "ordering"
    RELEASING = "releasing"

    def __str__(self) -> str:
        return str(self.value)
