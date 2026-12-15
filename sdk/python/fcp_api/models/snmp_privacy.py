from enum import StrEnum

class SnmpPrivacy(StrEnum):
    AES128 = "aes128"
    AES192 = "aes192"
    AES256 = "aes256"
    NONE = "none"

    def __str__(self) -> str:
        return str(self.value)
