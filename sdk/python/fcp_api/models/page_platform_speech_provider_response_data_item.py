from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.speech_purpose import SpeechPurpose
from typing import cast
import datetime

if TYPE_CHECKING:
  from ..models.page_platform_speech_provider_response_data_item_entry import PagePlatformSpeechProviderResponseDataItemEntry





T = TypeVar("T", bound="PagePlatformSpeechProviderResponseDataItem")



@_attrs_define
class PagePlatformSpeechProviderResponseDataItem:
    """ A platform speech provider as the API shows it: its entry without
    secrets, and which secrets are set.

        Attributes:
            id (str): `speech-<uuid>`.
            purpose (SpeechPurpose): What a platform provider does: speak (`[[tts.providers]]`) or hear
                (`[stt.providers.<name>]`).
            name (str):
            type_ (str): Its `type`: `piper`, `local`, `openai`, `google_cloud`, `elevenlabs`,
                `azure`, `aws_polly` to speak; `deepgram`, `openai`, `local`,
                `remote` to hear.
            entry (PagePlatformSpeechProviderResponseDataItemEntry): The file's table for it, `type` included, without its
                secrets.
            secrets_set (list[str]): The secret fields set (`api_key`, `secret_access_key`,
                `auth_token`); never their values.
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
     """

    id: str
    purpose: SpeechPurpose
    name: str
    type_: str
    entry: PagePlatformSpeechProviderResponseDataItemEntry
    secrets_set: list[str]
    created_at: datetime.datetime
    updated_at: datetime.datetime
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.page_platform_speech_provider_response_data_item_entry import PagePlatformSpeechProviderResponseDataItemEntry # noqa: PLC0415
        id = self.id

        purpose = self.purpose.value

        name = self.name

        type_ = self.type_

        entry = self.entry.to_dict()

        secrets_set = self.secrets_set



        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "purpose": purpose,
            "name": name,
            "type": type_,
            "entry": entry,
            "secrets_set": secrets_set,
            "created_at": created_at,
            "updated_at": updated_at,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.page_platform_speech_provider_response_data_item_entry import PagePlatformSpeechProviderResponseDataItemEntry # noqa: PLC0415
        d = dict(src_dict)
        id = d.pop("id")

        purpose = SpeechPurpose(d.pop("purpose"))




        name = d.pop("name")

        type_ = d.pop("type")

        entry = PagePlatformSpeechProviderResponseDataItemEntry.from_dict(d.pop("entry"))




        secrets_set = cast(list[str], d.pop("secrets_set"))


        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        page_platform_speech_provider_response_data_item = cls(
            id=id,
            purpose=purpose,
            name=name,
            type_=type_,
            entry=entry,
            secrets_set=secrets_set,
            created_at=created_at,
            updated_at=updated_at,
        )


        page_platform_speech_provider_response_data_item.additional_properties = d
        return page_platform_speech_provider_response_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
