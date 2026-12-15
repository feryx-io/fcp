from enum import StrEnum

class SnmpVersion(StrEnum):
    V2C = "v2c"
    V3 = "v3"

    def __str__(self) -> str:
        return str(self.value)
