from enum import StrEnum

class PushProvider(StrEnum):
    APNS = "apns"
    FCM = "fcm"
    RELAY = "relay"

    def __str__(self) -> str:
        return str(self.value)
