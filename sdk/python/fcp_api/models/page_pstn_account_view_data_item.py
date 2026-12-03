from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.pstn_account_status import PstnAccountStatus
from ..models.pstn_provider_kind import PstnProviderKind
from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.pstn_account_settings import PstnAccountSettings
  from ..models.pstn_offer_terms import PstnOfferTerms





T = TypeVar("T", bound="PagePstnAccountViewDataItem")



@_attrs_define
class PagePstnAccountViewDataItem:
    """ An account as the API shows it: never its credentials.

        Attributes:
            id (str):
            provider (PstnProviderKind): A provider FCP can drive.
            name (str):
            status (PstnAccountStatus): Whether the account's credentials last worked.
            created_at (str):
            updated_at (str):
            tenant_id (None | str | Unset): The tenant that pays; none is the platform's.
            account_ref (None | str | Unset): What names the account without opening it: Twilio's account SID
                (and API key SID). Not shown to a tenant for the platform's.
            settings (None | PstnAccountSettings | Unset):
            status_reason (None | str | Unset): Why it is failing or unchecked, in the provider's words.
            checked_at (None | str | Unset):
            created_by (None | str | Unset):
            offer (None | PstnOfferTerms | Unset):
     """

    id: str
    provider: PstnProviderKind
    name: str
    status: PstnAccountStatus
    created_at: str
    updated_at: str
    tenant_id: None | str | Unset = UNSET
    account_ref: None | str | Unset = UNSET
    settings: None | PstnAccountSettings | Unset = UNSET
    status_reason: None | str | Unset = UNSET
    checked_at: None | str | Unset = UNSET
    created_by: None | str | Unset = UNSET
    offer: None | PstnOfferTerms | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.pstn_account_settings import PstnAccountSettings # noqa: PLC0415
        from ..models.pstn_offer_terms import PstnOfferTerms # noqa: PLC0415
        id = self.id

        provider = self.provider.value

        name = self.name

        status = self.status.value

        created_at = self.created_at

        updated_at = self.updated_at

        tenant_id: None | str | Unset
        if isinstance(self.tenant_id, Unset):
            tenant_id = UNSET
        else:
            tenant_id = self.tenant_id

        account_ref: None | str | Unset
        if isinstance(self.account_ref, Unset):
            account_ref = UNSET
        else:
            account_ref = self.account_ref

        settings: dict[str, Any] | None | Unset
        if isinstance(self.settings, Unset):
            settings = UNSET
        elif isinstance(self.settings, PstnAccountSettings):
            settings = self.settings.to_dict()
        else:
            settings = self.settings

        status_reason: None | str | Unset
        if isinstance(self.status_reason, Unset):
            status_reason = UNSET
        else:
            status_reason = self.status_reason

        checked_at: None | str | Unset
        if isinstance(self.checked_at, Unset):
            checked_at = UNSET
        else:
            checked_at = self.checked_at

        created_by: None | str | Unset
        if isinstance(self.created_by, Unset):
            created_by = UNSET
        else:
            created_by = self.created_by

        offer: dict[str, Any] | None | Unset
        if isinstance(self.offer, Unset):
            offer = UNSET
        elif isinstance(self.offer, PstnOfferTerms):
            offer = self.offer.to_dict()
        else:
            offer = self.offer


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "provider": provider,
            "name": name,
            "status": status,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if tenant_id is not UNSET:
            field_dict["tenant_id"] = tenant_id
        if account_ref is not UNSET:
            field_dict["account_ref"] = account_ref
        if settings is not UNSET:
            field_dict["settings"] = settings
        if status_reason is not UNSET:
            field_dict["status_reason"] = status_reason
        if checked_at is not UNSET:
            field_dict["checked_at"] = checked_at
        if created_by is not UNSET:
            field_dict["created_by"] = created_by
        if offer is not UNSET:
            field_dict["offer"] = offer

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.pstn_account_settings import PstnAccountSettings # noqa: PLC0415
        from ..models.pstn_offer_terms import PstnOfferTerms # noqa: PLC0415
        d = dict(src_dict)
        id = d.pop("id")

        provider = PstnProviderKind(d.pop("provider"))




        name = d.pop("name")

        status = PstnAccountStatus(d.pop("status"))




        created_at = d.pop("created_at")

        updated_at = d.pop("updated_at")

        def _parse_tenant_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        tenant_id = _parse_tenant_id(d.pop("tenant_id", UNSET))


        def _parse_account_ref(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        account_ref = _parse_account_ref(d.pop("account_ref", UNSET))


        def _parse_settings(data: object) -> None | PstnAccountSettings | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                settings_type_0 = PstnAccountSettings.from_dict(data)



                return settings_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | PstnAccountSettings | Unset, data)

        settings = _parse_settings(d.pop("settings", UNSET))


        def _parse_status_reason(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        status_reason = _parse_status_reason(d.pop("status_reason", UNSET))


        def _parse_checked_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        checked_at = _parse_checked_at(d.pop("checked_at", UNSET))


        def _parse_created_by(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        created_by = _parse_created_by(d.pop("created_by", UNSET))


        def _parse_offer(data: object) -> None | PstnOfferTerms | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                offer_type_0 = PstnOfferTerms.from_dict(data)



                return offer_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | PstnOfferTerms | Unset, data)

        offer = _parse_offer(d.pop("offer", UNSET))


        page_pstn_account_view_data_item = cls(
            id=id,
            provider=provider,
            name=name,
            status=status,
            created_at=created_at,
            updated_at=updated_at,
            tenant_id=tenant_id,
            account_ref=account_ref,
            settings=settings,
            status_reason=status_reason,
            checked_at=checked_at,
            created_by=created_by,
            offer=offer,
        )


        page_pstn_account_view_data_item.additional_properties = d
        return page_pstn_account_view_data_item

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
