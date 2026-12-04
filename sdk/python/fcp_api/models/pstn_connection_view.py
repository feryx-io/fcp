from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast
import datetime

if TYPE_CHECKING:
  from ..models.pstn_connection_view_provider_ids import PstnConnectionViewProviderIds





T = TypeVar("T", bound="PstnConnectionView")



@_attrs_define
class PstnConnectionView:
    """ An account's connection (§3.2): the provider's objects, FCP's trunk,
    and what differs from what they should be.

        Attributes:
            account_id (str):
            name (str): The provider's name for it (`fcp-<id>`), and Twilio's trunk domain.
            provider_ids (PstnConnectionViewProviderIds): The provider's objects by id (`trunk_sid`, `credential_list_sid`;
                `connection_id`, `outbound_voice_profile_id`).
            drift (list[str]): Each difference the last look found; empty when it matched.
            created_at (datetime.datetime):
            trunk_id (None | str | Unset): FCP's trunk; none once it is gone, which a repair makes again.
            checked_at (datetime.datetime | None | Unset):
     """

    account_id: str
    name: str
    provider_ids: PstnConnectionViewProviderIds
    drift: list[str]
    created_at: datetime.datetime
    trunk_id: None | str | Unset = UNSET
    checked_at: datetime.datetime | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.pstn_connection_view_provider_ids import PstnConnectionViewProviderIds # noqa: PLC0415
        account_id = self.account_id

        name = self.name

        provider_ids = self.provider_ids.to_dict()

        drift = self.drift



        created_at = self.created_at.isoformat()

        trunk_id: None | str | Unset
        if isinstance(self.trunk_id, Unset):
            trunk_id = UNSET
        else:
            trunk_id = self.trunk_id

        checked_at: None | str | Unset
        if isinstance(self.checked_at, Unset):
            checked_at = UNSET
        elif isinstance(self.checked_at, datetime.datetime):
            checked_at = self.checked_at.isoformat()
        else:
            checked_at = self.checked_at


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "account_id": account_id,
            "name": name,
            "provider_ids": provider_ids,
            "drift": drift,
            "created_at": created_at,
        })
        if trunk_id is not UNSET:
            field_dict["trunk_id"] = trunk_id
        if checked_at is not UNSET:
            field_dict["checked_at"] = checked_at

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.pstn_connection_view_provider_ids import PstnConnectionViewProviderIds # noqa: PLC0415
        d = dict(src_dict)
        account_id = d.pop("account_id")

        name = d.pop("name")

        provider_ids = PstnConnectionViewProviderIds.from_dict(d.pop("provider_ids"))




        drift = cast(list[str], d.pop("drift"))


        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        def _parse_trunk_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        trunk_id = _parse_trunk_id(d.pop("trunk_id", UNSET))


        def _parse_checked_at(data: object) -> datetime.datetime | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                checked_at_type_0 = datetime.datetime.fromisoformat(data)



                return checked_at_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(datetime.datetime | None | Unset, data)

        checked_at = _parse_checked_at(d.pop("checked_at", UNSET))


        pstn_connection_view = cls(
            account_id=account_id,
            name=name,
            provider_ids=provider_ids,
            drift=drift,
            created_at=created_at,
            trunk_id=trunk_id,
            checked_at=checked_at,
        )


        pstn_connection_view.additional_properties = d
        return pstn_connection_view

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
