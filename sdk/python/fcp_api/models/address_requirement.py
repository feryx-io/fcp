from enum import StrEnum

class AddressRequirement(StrEnum):
    ANY = "any"
    FOREIGN = "foreign"
    LOCAL = "local"
    NONE = "none"

    def __str__(self) -> str:
        return str(self.value)
