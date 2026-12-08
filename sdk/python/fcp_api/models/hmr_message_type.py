from enum import StrEnum

class HmrMessageType(StrEnum):
    ANY = "Any"
    REQUEST = "Request"
    RESPONSE = "Response"

    def __str__(self) -> str:
        return str(self.value)
